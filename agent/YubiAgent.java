import android.app.UiAutomation;
import android.graphics.Bitmap;
import android.graphics.Rect;
import android.os.HandlerThread;
import android.os.Looper;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;

import java.io.BufferedOutputStream;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.List;

public final class YubiAgent {
    private static UiAutomation sUi;

    private static UiAutomation connectUiAutomation() throws Exception {
        HandlerThread ht = new HandlerThread("YubiUiAutomation");
        ht.start();
        Class<?> connCls = Class.forName("android.app.UiAutomationConnection");
        Object conn = connCls.getDeclaredConstructor().newInstance();
        Class<?> iConnCls = Class.forName("android.app.IUiAutomationConnection");
        Constructor<UiAutomation> ctor = UiAutomation.class.getDeclaredConstructor(Looper.class, iConnCls);
        ctor.setAccessible(true);
        UiAutomation ui = ctor.newInstance(ht.getLooper(), conn);
        try {
            Method m = UiAutomation.class.getMethod("connect", int.class);
            m.invoke(ui, 1); // FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES
        } catch (Throwable ignored) {
            Method m = UiAutomation.class.getMethod("connect");
            m.invoke(ui);
        }
        return ui;
    }

    private static String clean(CharSequence cs) {
        if (cs == null || cs.length() == 0) return "";
        String s = cs.toString();
        if (s.indexOf('\t') < 0 && s.indexOf('\n') < 0 && s.indexOf('\r') < 0) return s;
        return s.replace('\t', ' ').replace('\n', ' ').replace('\r', ' ');
    }

    private static void walk(AccessibilityNodeInfo node, boolean interOnly, int[] idx, Rect r, StringBuilder sb, int depth) {
        if (node == null || depth > 64) return;
        if (node.isVisibleToUser()) {
            node.getBoundsInScreen(r);
            if (r.right > r.left && r.bottom > r.top) {
                String resId = node.getViewIdResourceName();
                String shortId = "";
                if (resId != null && !resId.isEmpty()) {
                    int p = resId.indexOf(":id/");
                    shortId = p >= 0 ? resId.substring(p + 4) : resId;
                }
                String desc = clean(node.getContentDescription());
                String text = clean(node.getText());
                String label = !desc.isEmpty() ? desc : text;
                CharSequence clsCs = node.getClassName();
                String cls = clsCs != null ? clsCs.toString() : "";
                boolean clickable = node.isClickable();
                boolean focusable = node.isFocusable();
                boolean editable = node.isEditable() || cls.contains("EditText");
                boolean isInter = clickable || editable || (focusable && (!shortId.isEmpty() || !label.isEmpty()));

                boolean keep = interOnly ? isInter : (isInter || !shortId.isEmpty() || !label.isEmpty());
                if (keep) {
                    String role = editable ? "input" : ((clickable || cls.contains("Button")) ? "button" : "text");
                    int cx = (r.left + r.right) / 2;
                    int cy = (r.top + r.bottom) / 2;
                    sb.append("@e").append(idx[0]++)
                      .append('\t').append(role)
                      .append('\t').append(clean(shortId))
                      .append('\t').append(label)
                      .append('\t').append(cx)
                      .append('\t').append(cy)
                      .append('\t').append(r.left).append(',').append(r.top).append(',').append(r.right).append(',').append(r.bottom)
                      .append('\n');
                }
            }
        }
        int n = node.getChildCount();
        for (int i = 0; i < n; i++) {
            AccessibilityNodeInfo ch = node.getChild(i);
            if (ch != null) {
                walk(ch, interOnly, idx, r, sb, depth + 1);
            }
        }
    }

    private static String dumpUi(boolean interOnly) {
        StringBuilder sb = new StringBuilder(4096);
        int[] idx = new int[]{1};
        Rect r = new Rect();
        AccessibilityNodeInfo root = sUi.getRootInActiveWindow();
        if (root != null) {
            walk(root, interOnly, idx, r, sb, 0);
        } else {
            List<AccessibilityWindowInfo> wins = sUi.getWindows();
            if (wins != null) {
                for (AccessibilityWindowInfo w : wins) {
                    AccessibilityNodeInfo wr = w.getRoot();
                    if (wr != null) walk(wr, interOnly, idx, r, sb, 0);
                }
            }
        }
        sb.append("__END__\n");
        return sb.toString();
    }

    public static void main(String[] args) throws Exception {
        int port = args.length > 0 ? Integer.parseInt(args[0]) : 29384;
        if (Looper.getMainLooper() == null) {
            Looper.prepareMainLooper();
        }
        sUi = connectUiAutomation();
        ServerSocket server = new ServerSocket(port, 8, InetAddress.getByName("127.0.0.1"));
        server.setReuseAddress(true);
        System.out.println("YUBI_AGENT_READY:" + port);
        System.out.flush();

        boolean running = true;
        while (running) {
            try (Socket sock = server.accept()) {
                sock.setTcpNoDelay(true);
                BufferedReader br = new BufferedReader(new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8));
                OutputStream os = new BufferedOutputStream(sock.getOutputStream(), 65536);
                String line;
                while ((line = br.readLine()) != null) {
                    String cmd = line.trim();
                    if (cmd.isEmpty()) continue;
                    if (cmd.equals("PING")) {
                        os.write("PONG\n".getBytes(StandardCharsets.UTF_8));
                        os.flush();
                    } else if (cmd.equals("DUMP") || cmd.equals("DUMP_INTER")) {
                        String tsv = dumpUi(cmd.equals("DUMP_INTER"));
                        os.write(tsv.getBytes(StandardCharsets.UTF_8));
                        os.flush();
                    } else if (cmd.equals("SHOT") || cmd.equals("SHOT_JPG")) {
                        Bitmap bmp = sUi.takeScreenshot();
                        if (bmp == null) {
                            os.write("ERR screenshot null\n".getBytes(StandardCharsets.UTF_8));
                            os.flush();
                        } else {
                            ByteArrayOutputStream baos = new ByteArrayOutputStream(131072);
                            if (cmd.equals("SHOT_JPG")) {
                                bmp.compress(Bitmap.CompressFormat.JPEG, 85, baos);
                            } else {
                                bmp.compress(Bitmap.CompressFormat.PNG, 0, baos);
                            }
                            bmp.recycle();
                            byte[] data = baos.toByteArray();
                            os.write(("OK " + data.length + "\n").getBytes(StandardCharsets.UTF_8));
                            os.write(data);
                            os.flush();
                        }
                    } else if (cmd.equals("QUIT")) {
                        os.write("OK\n".getBytes(StandardCharsets.UTF_8));
                        os.flush();
                        running = false;
                        break;
                    } else {
                        os.write("ERR unknown\n".getBytes(StandardCharsets.UTF_8));
                        os.flush();
                    }
                }
            } catch (Throwable t) {
                // Keep server alive across client disconnects
            }
        }
        try {
            Method m = UiAutomation.class.getMethod("disconnect");
            m.invoke(sUi);
        } catch (Throwable ignored) {}
        server.close();
    }
}
