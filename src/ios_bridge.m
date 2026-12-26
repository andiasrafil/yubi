#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <objc/runtime.h>
#import <objc/message.h>
#import <dlfcn.h>
#import <stdlib.h>
#import <string.h>

// MARK: - IndigoHID C function typedefs (loaded via dlsym from SimulatorKit)

// IndigoHIDMessageForMouseNSEvent(CGPoint *p0, CGPoint *p1, int target, int eventType, int flags, double width, double h1, double height)
typedef void *(*IndigoMouseFn)(CGPoint *p0, CGPoint *p1, int32_t target, int32_t eventType, int32_t flags, double w, double h1, double h2);
// IndigoHIDMessageForButton(int keyCode, int op, int target)
typedef void *(*IndigoButtonFn)(int32_t keyCode, int32_t op, int32_t target);
// IndigoHIDMessageForKeyboardArbitrary(uint32_t keyCode, int32_t op)
typedef void *(*IndigoKeyboardFn)(uint32_t keyCode, int32_t op);

// Event types used by IndigoHIDMessageForMouseNSEvent
enum {
    INDIGO_TARGET_HARDWARE = 0x32,
    INDIGO_TOUCH_DOWN      = 1, // NSEventTypeLeftMouseDown
    INDIGO_TOUCH_UP        = 2, // NSEventTypeLeftMouseUp
    INDIGO_TOUCH_DRAG      = 6, // NSEventTypeLeftMouseDragged
    INDIGO_KEY_DOWN        = 1,
    INDIGO_KEY_UP          = 2,
};

// MARK: - Global cached handles (makes daemon mode zero-overhead after first call)

static BOOL g_loaded = NO;
static IndigoMouseFn g_indigoMouse = NULL;
static IndigoButtonFn g_indigoButton = NULL;
static IndigoKeyboardFn g_indigoKeyboard = NULL;
static id g_serviceContext = nil;
static NSMutableDictionary<NSString *, id> *g_hidClients = nil;

static BOOL ensure_frameworks(char **err_out) {
    if (g_loaded) return YES;

    void *cs = dlopen("/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator", RTLD_NOW);
    if (!cs) {
        if (err_out) *err_out = strdup("Failed to dlopen CoreSimulator.framework");
        return NO;
    }

    const char *sk_paths[] = {
        "/Applications/Xcode.app/Contents/SharedFrameworks/SimulatorKit.framework/SimulatorKit",
        "/Library/Developer/PrivateFrameworks/SimulatorKit.framework/SimulatorKit",
        NULL
    };
    void *sk = NULL;
    for (int i = 0; sk_paths[i] != NULL; i++) {
        sk = dlopen(sk_paths[i], RTLD_NOW);
        if (sk) break;
    }
    if (!sk) {
        if (err_out) *err_out = strdup("Failed to dlopen SimulatorKit.framework");
        return NO;
    }

    dlopen("/System/Library/PrivateFrameworks/AccessibilityPlatformTranslation.framework/AccessibilityPlatformTranslation", RTLD_NOW);

    g_indigoMouse = (IndigoMouseFn)dlsym(sk, "IndigoHIDMessageForMouseNSEvent");
    g_indigoButton = (IndigoButtonFn)dlsym(sk, "IndigoHIDMessageForButton");
    g_indigoKeyboard = (IndigoKeyboardFn)dlsym(sk, "IndigoHIDMessageForKeyboardArbitrary");
    if (!g_indigoMouse) {
        if (err_out) *err_out = strdup("IndigoHIDMessageForMouseNSEvent symbol not found");
        return NO;
    }

    Class ctxCls = objc_getClass("SimServiceContext");
    NSError *err = nil;
    SEL sharedSel = sel_registerName("sharedServiceContextForDeveloperDir:error:");
    g_serviceContext = ((id (*)(id, SEL, id, NSError **))objc_msgSend)(
        (id)ctxCls, sharedSel, @"/Applications/Xcode.app/Contents/Developer", &err
    );
    if (!g_serviceContext) {
        NSString *msg = err ? err.localizedDescription : @"SimServiceContext init failed";
        if (err_out) *err_out = strdup(msg.UTF8String);
        return NO;
    }

    g_hidClients = [NSMutableDictionary dictionary];
    g_loaded = YES;
    return YES;
}

static id get_device_set(char **err_out) {
    NSError *err = nil;
    SEL setSel = sel_registerName("defaultDeviceSetWithError:");
    id deviceSet = ((id (*)(id, SEL, NSError **))objc_msgSend)(g_serviceContext, setSel, &err);
    if (!deviceSet && err_out) {
        NSString *msg = err ? err.localizedDescription : @"defaultDeviceSetWithError failed";
        *err_out = strdup(msg.UTF8String);
    }
    return deviceSet;
}

static id find_device(const char *udid_c, char **err_out) {
    id deviceSet = get_device_set(err_out);
    if (!deviceSet) return nil;

    SEL mapSel = sel_registerName("devicesByUDID");
    NSDictionary *byUDID = ((id (*)(id, SEL))objc_msgSend)(deviceSet, mapSel);
    NSUUID *uuid = [[NSUUID alloc] initWithUUIDString:[NSString stringWithUTF8String:udid_c]];
    id device = uuid ? byUDID[uuid] : nil;
    if (!device && err_out) {
        NSString *msg = [NSString stringWithFormat:@"Simulator UDID not found: %s", udid_c];
        *err_out = strdup(msg.UTF8String);
    }
    return device;
}

static CGSize get_device_screen_points(id device) {
    id devType = ((id (*)(id, SEL))objc_msgSend)(device, sel_registerName("deviceType"));
    if (!devType) return CGSizeMake(393.0, 852.0);
    CGSize px = ((CGSize (*)(id, SEL))objc_msgSend)(devType, sel_registerName("mainScreenSize"));
    float scale = ((float (*)(id, SEL))objc_msgSend)(devType, sel_registerName("mainScreenScale"));
    if (scale <= 0.0f) scale = 3.0f;
    if (px.width <= 0.0 || px.height <= 0.0) return CGSizeMake(393.0, 852.0);
    return CGSizeMake(px.width / (double)scale, px.height / (double)scale);
}

static id get_hid_client(const char *udid_c, id device, char **err_out) {
    NSString *key = [NSString stringWithUTF8String:udid_c];
    id existing = g_hidClients[key];
    if (existing) return existing;

    Class hidCls = objc_getClass("_TtC12SimulatorKit24SimDeviceLegacyHIDClient");
    if (!hidCls) hidCls = objc_getClass("SimDeviceLegacyHIDClient");
    if (!hidCls) {
        if (err_out) *err_out = strdup("SimDeviceLegacyHIDClient class not found");
        return nil;
    }

    NSError *err = nil;
    id allocObj = ((id (*)(id, SEL))objc_msgSend)((id)hidCls, sel_registerName("alloc"));
    id client = ((id (*)(id, SEL, id, NSError **))objc_msgSend)(
        allocObj, sel_registerName("initWithDevice:error:"), device, &err
    );
    if (!client) {
        NSString *msg = err ? err.localizedDescription : @"SimDeviceLegacyHIDClient initWithDevice failed";
        if (err_out) *err_out = strdup(msg.UTF8String);
        return nil;
    }
    g_hidClients[key] = client;
    return client;
}

static BOOL send_hid_message_sync(id client, void *msg, char **err_out) {
    if (!msg) {
        if (err_out) *err_out = strdup("IndigoHIDMessage returned NULL");
        return NO;
    }
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    __block NSError *sendErr = nil;
    dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE, 0);

    SEL sendSel = sel_registerName("sendWithMessage:freeWhenDone:completionQueue:completion:");
    void (^completion)(NSError *) = ^(NSError *e) {
        sendErr = e;
        dispatch_semaphore_signal(sem);
    };
    ((void (*)(id, SEL, void *, BOOL, dispatch_queue_t, id))objc_msgSend)(
        client, sendSel, msg, YES, q, completion
    );

    long timedOut = dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(5 * NSEC_PER_SEC)));
    if (timedOut != 0) {
        if (err_out) *err_out = strdup("HID send timed out");
        return NO;
    }
    if (sendErr) {
        if (err_out) *err_out = strdup(sendErr.localizedDescription.UTF8String);
        return NO;
    }
    return YES;
}

// MARK: - Accessibility Bridge Delegate for AXPTranslator (AXPTranslationTokenDelegateHelper)

typedef id (^BonsaiAXBridgeBlock)(id request);

@interface BonsaiAXBridge : NSObject
@property (nonatomic, strong) id simDevice;
@end

@implementation BonsaiAXBridge
- (BonsaiAXBridgeBlock)accessibilityTranslationDelegateBridgeCallback {
    return [self accessibilityTranslationDelegateBridgeCallbackWithToken:nil];
}
- (BonsaiAXBridgeBlock)accessibilityTranslationDelegateBridgeCallbackWithToken:(NSString *)token {
    id device = self.simDevice;
    return ^id(id request) {
        if (!device || !request) return nil;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block id result = nil;
        dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE, 0);
        SEL sendSel = sel_registerName("sendAccessibilityRequestAsync:completionQueue:completionHandler:");
        ((void (*)(id, SEL, id, dispatch_queue_t, id))objc_msgSend)(
            device, sendSel, request, q, ^(id response) {
                result = response;
                dispatch_semaphore_signal(sem);
            }
        );
        dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(5 * NSEC_PER_SEC)));
        return result;
    };
}
- (id)accessibilityTranslationRootParent {
    return nil;
}
- (id)accessibilityTranslationRootParentWithToken:(NSString *)token {
    return nil;
}
- (CGRect)accessibilityTranslationConvertPlatformFrameToSystem:(CGRect)rect {
    return rect;
}
- (CGRect)accessibilityTranslationConvertPlatformFrameToSystem:(CGRect)rect withToken:(NSString *)token {
    return rect;
}
@end

static NSMutableDictionary<NSString *, BonsaiAXBridge *> *g_axBridges = nil;

static void collect_ax_element(id elem, NSMutableArray *out, int depth) {
    if (!elem || depth > 25 || out.count > 1000) return;

    NSString *role = @"";
    NSString *label = @"";
    NSString *identifier = @"";
    NSString *value = @"";
    BOOL enabled = YES;
    CGRect frame = CGRectZero;

    if ([elem respondsToSelector:@selector(accessibilityRole)]) {
        id r = [elem performSelector:@selector(accessibilityRole)];
        if ([r isKindOfClass:[NSString class]]) role = r;
    }
    if ([elem respondsToSelector:@selector(accessibilityLabel)]) {
        id l = [elem performSelector:@selector(accessibilityLabel)];
        if ([l isKindOfClass:[NSString class]]) label = l;
    }
    if (label.length == 0 && [elem respondsToSelector:@selector(accessibilityTitle)]) {
        id t = [elem performSelector:@selector(accessibilityTitle)];
        if ([t isKindOfClass:[NSString class]]) label = t;
    }
    if ([elem respondsToSelector:@selector(accessibilityIdentifier)]) {
        id ident = [elem performSelector:@selector(accessibilityIdentifier)];
        if ([ident isKindOfClass:[NSString class]]) identifier = ident;
    }
    if ([elem respondsToSelector:@selector(accessibilityValue)]) {
        id v = [elem performSelector:@selector(accessibilityValue)];
        if (v) value = [NSString stringWithFormat:@"%@", v];
    }
    if ([elem respondsToSelector:@selector(isAccessibilityEnabled)]) {
        enabled = ((BOOL (*)(id, SEL))objc_msgSend)(elem, @selector(isAccessibilityEnabled));
    }
    if ([elem respondsToSelector:@selector(accessibilityFrame)]) {
        frame = ((CGRect (*)(id, SEL))objc_msgSend)(elem, @selector(accessibilityFrame));
    }

    if (frame.size.width > 0 && frame.size.height > 0 &&
        (role.length > 0 || label.length > 0 || identifier.length > 0)) {
        [out addObject:@{
            @"role": role ?: @"",
            @"identifier": identifier ?: @"",
            @"label": label ?: @"",
            @"value": value ?: @"",
            @"enabled": @(enabled),
            @"frame": @{
                @"x": @((int)frame.origin.x),
                @"y": @((int)frame.origin.y),
                @"width": @((int)frame.size.width),
                @"height": @((int)frame.size.height),
            }
        }];
    }

    if ([elem respondsToSelector:@selector(accessibilityChildren)]) {
        id children = [elem performSelector:@selector(accessibilityChildren)];
        if ([children isKindOfClass:[NSArray class]]) {
            for (id child in (NSArray *)children) {
                collect_ax_element(child, out, depth + 1);
            }
        }
    }
}

// MARK: - Exported C ABI for Rust

char *sim_list_devices_json(char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return NULL;
        id deviceSet = get_device_set(err_out);
        if (!deviceSet) return NULL;

        NSArray *devices = ((id (*)(id, SEL))objc_msgSend)(deviceSet, sel_registerName("devices"));
        NSMutableArray *out = [NSMutableArray array];
        for (id dev in devices) {
            NSUUID *udid = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("UDID"));
            NSString *name = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("name"));
            NSString *stateStr = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("stateString"));
            CGSize pts = get_device_screen_points(dev);
            [out addObject:@{
                @"udid": udid ? udid.UUIDString : @"",
                @"name": name ?: @"",
                @"state": stateStr ?: @"",
                @"width": @((int)pts.width),
                @"height": @((int)pts.height),
            }];
        }
        NSData *json = [NSJSONSerialization dataWithJSONObject:out options:0 error:nil];
        NSString *s = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
        return strdup(s ? s.UTF8String : "[]");
    }
}

int sim_tap(const char *udid, double x, double y, char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        CGSize pts = get_device_screen_points(device);
        CGPoint pt = CGPointMake(x, y);

        void *downMsg = g_indigoMouse(&pt, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DOWN, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, downMsg, err_out)) return -1;

        usleep(25000); // 25ms natural tap press

        void *upMsg = g_indigoMouse(&pt, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_UP, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, upMsg, err_out)) return -1;

        return 0;
    }
}

int sim_swipe(const char *udid, double x1, double y1, double x2, double y2, int steps, int duration_ms, char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        if (steps < 2) steps = 10;
        if (duration_ms < 200) duration_ms = 250;
        CGSize pts = get_device_screen_points(device);

        CGPoint pStart = CGPointMake(x1, y1);
        void *downMsg = g_indigoMouse(&pStart, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DOWN, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, downMsg, err_out)) return -1;

        useconds_t step_us = (useconds_t)((duration_ms * 1000) / steps);
        if (step_us < 20000) step_us = 20000; // >= 20ms to clear IndigoHID's 16ms drag throttle
        for (int i = 1; i <= steps; i++) {
            usleep(step_us);
            double t = (double)i / (double)steps;
            CGPoint p = CGPointMake(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
            void *dragMsg = g_indigoMouse(&p, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DRAG, 0, pts.width, pts.height, pts.height);
            if (!dragMsg) continue;
            if (!send_hid_message_sync(client, dragMsg, err_out)) return -1;
        }

        usleep(20000);
        CGPoint pEnd = CGPointMake(x2, y2);
        void *upMsg = g_indigoMouse(&pEnd, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_UP, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, upMsg, err_out)) return -1;
        return 0;
    }
}

int sim_button(const char *udid, int key_code, char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return -1;
        if (!g_indigoButton) {
            if (err_out) *err_out = strdup("IndigoHIDMessageForButton symbol not found");
            return -1;
        }
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        void *downMsg = g_indigoButton(key_code, 1, INDIGO_TARGET_HARDWARE);
        if (!send_hid_message_sync(client, downMsg, err_out)) return -1;
        usleep(50000);
        void *upMsg = g_indigoButton(key_code, 2, INDIGO_TARGET_HARDWARE);
        if (!send_hid_message_sync(client, upMsg, err_out)) return -1;
        return 0;
    }
}

static uint32_t ascii_to_usb_hid(char c, BOOL *need_shift) {
    *need_shift = NO;
    if (c >= 'a' && c <= 'z') return (uint32_t)(0x04 + (c - 'a'));
    if (c >= 'A' && c <= 'Z') { *need_shift = YES; return (uint32_t)(0x04 + (c - 'A')); }
    if (c >= '1' && c <= '9') return (uint32_t)(0x1E + (c - '1'));
    if (c == '0') return 0x27;
    switch (c) {
        case '\n': case '\r': return 0x28;
        case '\t': return 0x2B;
        case ' ':  return 0x2C;
        case '-':  return 0x2D;
        case '_':  *need_shift = YES; return 0x2D;
        case '=':  return 0x2E;
        case '+':  *need_shift = YES; return 0x2E;
        case '[':  return 0x2F;
        case ']':  return 0x30;
        case ';':  return 0x33;
        case ':':  *need_shift = YES; return 0x33;
        case '\'': return 0x34;
        case '"':  *need_shift = YES; return 0x34;
        case ',':  return 0x36;
        case '.':  return 0x37;
        case '/':  return 0x38;
        case '?':  *need_shift = YES; return 0x38;
        case '!':  *need_shift = YES; return 0x1E;
        case '@':  *need_shift = YES; return 0x1F;
        case '#':  *need_shift = YES; return 0x20;
        case '$':  *need_shift = YES; return 0x21;
        case '%':  *need_shift = YES; return 0x22;
        default:   return 0;
    }
}

int sim_type(const char *udid, const char *text, char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return -1;
        if (!g_indigoKeyboard) {
            if (err_out) *err_out = strdup("IndigoHIDMessageForKeyboardArbitrary not found");
            return -1;
        }
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        for (size_t i = 0; text[i] != '\0'; i++) {
            BOOL shift = NO;
            uint32_t code = ascii_to_usb_hid(text[i], &shift);
            if (code == 0) continue;
            if (shift) {
                void *sd = g_indigoKeyboard(0xE1, INDIGO_KEY_DOWN);
                if (!send_hid_message_sync(client, sd, err_out)) return -1;
            }
            void *kd = g_indigoKeyboard(code, INDIGO_KEY_DOWN);
            if (!send_hid_message_sync(client, kd, err_out)) return -1;
            usleep(8000);
            void *ku = g_indigoKeyboard(code, INDIGO_KEY_UP);
            if (!send_hid_message_sync(client, ku, err_out)) return -1;
            if (shift) {
                void *su = g_indigoKeyboard(0xE1, INDIGO_KEY_UP);
                if (!send_hid_message_sync(client, su, err_out)) return -1;
            }
            usleep(8000);
        }
        return 0;
    }
}

static NSString *ax_copy_string(AXUIElementRef el, CFStringRef attr) {
    CFTypeRef val = NULL;
    if (AXUIElementCopyAttributeValue(el, attr, &val) != kAXErrorSuccess || !val) return @"";
    NSString *res = @"";
    if (CFGetTypeID(val) == CFStringGetTypeID()) {
        res = [(__bridge NSString *)val copy];
    }
    CFRelease(val);
    return res;
}

static BOOL ax_copy_rect(AXUIElementRef el, CGRect *outRect) {
    CFTypeRef posRef = NULL, szRef = NULL;
    if (AXUIElementCopyAttributeValue(el, kAXPositionAttribute, &posRef) != kAXErrorSuccess || !posRef) return NO;
    if (AXUIElementCopyAttributeValue(el, kAXSizeAttribute, &szRef) != kAXErrorSuccess || !szRef) {
        CFRelease(posRef);
        return NO;
    }
    CGPoint pt = CGPointZero;
    CGSize sz = CGSizeZero;
    BOOL ok1 = AXValueGetValue((AXValueRef)posRef, kAXValueCGPointType, &pt);
    BOOL ok2 = AXValueGetValue((AXValueRef)szRef, kAXValueCGSizeType, &sz);
    CFRelease(posRef);
    CFRelease(szRef);
    if (!ok1 || !ok2) return NO;
    *outRect = CGRectMake(pt.x, pt.y, sz.width, sz.height);
    return YES;
}

static void walk_axui_tree(AXUIElementRef el, CGRect vpRect, CGSize pts, NSMutableArray *out, int depth) {
    if (!el || depth > 18 || out.count > 600) return;

    NSString *role = ax_copy_string(el, kAXRoleAttribute);
    NSString *title = ax_copy_string(el, kAXTitleAttribute);
    NSString *desc = ax_copy_string(el, kAXDescriptionAttribute);
    NSString *ident = ax_copy_string(el, CFSTR("AXIdentifier"));
    NSString *label = desc.length > 0 ? desc : title;

    CGRect r = CGRectZero;
    if (ax_copy_rect(el, &r) && r.size.width > 2 && r.size.height > 2 && vpRect.size.width > 50 && vpRect.size.height > 50) {
        // Keep elements inside the simulator viewport that carry a label or identifier
        BOOL inside = (r.origin.x >= vpRect.origin.x - 4 &&
                       r.origin.y >= vpRect.origin.y - 4 &&
                       r.origin.x + r.size.width <= vpRect.origin.x + vpRect.size.width + 4 &&
                       r.origin.y + r.size.height <= vpRect.origin.y + vpRect.size.height + 4);
        BOOL isChrome = [role isEqualToString:@"AXWindow"] || [role isEqualToString:@"AXToolbar"] || [role isEqualToString:@"AXMenuBar"];
        if (inside && !isChrome && (label.length > 0 || ident.length > 0)) {
            double sx = pts.width / vpRect.size.width;
            double sy = pts.height / vpRect.size.height;
            int x = (int)round((r.origin.x - vpRect.origin.x) * sx);
            int y = (int)round((r.origin.y - vpRect.origin.y) * sy);
            int w = (int)round(r.size.width * sx);
            int h = (int)round(r.size.height * sy);
            if (w > 2 && h > 2) {
                [out addObject:@{
                    @"role": role ?: @"",
                    @"identifier": ident ?: @"",
                    @"label": label ?: @"",
                    @"value": @"",
                    @"enabled": @(YES),
                    @"frame": @{ @"x": @(x), @"y": @(y), @"width": @(w), @"height": @(h) }
                }];
            }
        }
    }

    CFTypeRef kidsRef = NULL;
    if (AXUIElementCopyAttributeValue(el, kAXChildrenAttribute, &kidsRef) == kAXErrorSuccess && kidsRef) {
        if (CFGetTypeID(kidsRef) == CFArrayGetTypeID()) {
            NSArray *kids = (__bridge NSArray *)kidsRef;
            for (id child in kids) {
                walk_axui_tree((__bridge AXUIElementRef)child, vpRect, pts, out, depth + 1);
            }
        }
        CFRelease(kidsRef);
    }
}

static void scan_ax_viewport(AXUIElementRef node, double targetRatio, CGRect *bestVp, double *bestDiff, int d) {
    if (d > 5) return;
    NSString *role = ax_copy_string(node, kAXRoleAttribute);
    CGRect r = CGRectZero;
    if ([role isEqualToString:@"AXGroup"] && ax_copy_rect(node, &r) && r.size.width > 120 && r.size.height > 200) {
        double ratio = r.size.width / r.size.height;
        double diff = fabs(ratio - targetRatio);
        if (diff < *bestDiff) {
            *bestDiff = diff;
            *bestVp = r;
        }
    }
    CFTypeRef kidsRef = NULL;
    if (AXUIElementCopyAttributeValue(node, kAXChildrenAttribute, &kidsRef) == kAXErrorSuccess && kidsRef) {
        if (CFGetTypeID(kidsRef) == CFArrayGetTypeID()) {
            for (id c in (__bridge NSArray *)kidsRef) {
                scan_ax_viewport((__bridge AXUIElementRef)c, targetRatio, bestVp, bestDiff, d + 1);
            }
        }
        CFRelease(kidsRef);
    }
}

static void find_sim_viewport_and_walk(AXUIElementRef win, CGSize pts, NSMutableArray *out) {
    CGRect winRect = CGRectZero;
    if (!ax_copy_rect(win, &winRect) || winRect.size.width < 100 || winRect.size.height < 100) return;

    CGRect bestVp = CGRectMake(winRect.origin.x, winRect.origin.y + 28, winRect.size.width, winRect.size.height - 28);
    double targetRatio = pts.width / fmax(pts.height, 1.0);
    double bestDiff = 99.0;
    scan_ax_viewport(win, targetRatio, &bestVp, &bestDiff, 0);
    walk_axui_tree(win, bestVp, pts, out, 0);
}

static void collect_axui_from_simulator(NSString *devName, CGSize pts, NSMutableArray *out) {
    if (!AXIsProcessTrusted()) return;
    NSArray<NSString *> *bundleIds = @[ @"com.apple.iphonesimulator", @"com.apple.dt.Devices" ];
    for (NSString *bid in bundleIds) {
        NSArray<NSRunningApplication *> *apps = [NSRunningApplication runningApplicationsWithBundleIdentifier:bid];
        for (NSRunningApplication *app in apps) {
            AXUIElementRef appEl = AXUIElementCreateApplication(app.processIdentifier);
            CFTypeRef winsRef = NULL;
            if (AXUIElementCopyAttributeValue(appEl, kAXWindowsAttribute, &winsRef) == kAXErrorSuccess && winsRef) {
                if (CFGetTypeID(winsRef) == CFArrayGetTypeID()) {
                    NSArray *wins = (__bridge NSArray *)winsRef;
                    for (id w in wins) {
                        AXUIElementRef winEl = (__bridge AXUIElementRef)w;
                        NSString *wTitle = ax_copy_string(winEl, kAXTitleAttribute);
                        if (devName.length == 0 || [wTitle localizedCaseInsensitiveContainsString:devName] || wins.count == 1) {
                            find_sim_viewport_and_walk(winEl, pts, out);
                            if (out.count > 0) break;
                        }
                    }
                }
                CFRelease(winsRef);
            }
            CFRelease(appEl);
            if (out.count > 0) return;
        }
    }
}

char *sim_describe_ui_json(const char *udid, char **err_out) {
    @autoreleasepool {
        if (!ensure_frameworks(err_out)) return NULL;
        id device = find_device(udid, err_out);
        if (!device) return NULL;

        Class translatorCls = objc_getClass("AXPTranslator");
        if (!translatorCls) {
            if (err_out) *err_out = strdup("AXPTranslator class not found");
            return NULL;
        }
        id translator = nil;
        if ([translatorCls respondsToSelector:sel_registerName("sharedmacOSInstance")]) {
            translator = ((id (*)(id, SEL))objc_msgSend)((id)translatorCls, sel_registerName("sharedmacOSInstance"));
        }
        if (!translator) {
            translator = ((id (*)(id, SEL))objc_msgSend)((id)translatorCls, sel_registerName("sharedInstance"));
        }
        if (!translator) {
            if (err_out) *err_out = strdup("AXPTranslator instance nil");
            return NULL;
        }

        NSString *token = nil;
        if ([device respondsToSelector:sel_registerName("accessibilityPlatformTranslationToken")]) {
            token = ((id (*)(id, SEL))objc_msgSend)(device, sel_registerName("accessibilityPlatformTranslationToken"));
        }
        if (!token) token = [NSString stringWithUTF8String:udid];

        if (!g_axBridges) g_axBridges = [NSMutableDictionary dictionary];
        BonsaiAXBridge *bridge = g_axBridges[token];
        if (!bridge) {
            bridge = [[BonsaiAXBridge alloc] init];
            bridge.simDevice = device;
            g_axBridges[token] = bridge;
        }
        if ([translator respondsToSelector:sel_registerName("setSupportsDelegateTokens:")]) {
            ((void (*)(id, SEL, BOOL))objc_msgSend)(translator, sel_registerName("setSupportsDelegateTokens:"), YES);
        }
        if ([translator respondsToSelector:sel_registerName("setBridgeDelegate:")]) {
            ((void (*)(id, SEL, id))objc_msgSend)(translator, sel_registerName("setBridgeDelegate:"), bridge);
        }
        if ([translator respondsToSelector:sel_registerName("setBridgeTokenDelegate:")]) {
            ((void (*)(id, SEL, id))objc_msgSend)(translator, sel_registerName("setBridgeTokenDelegate:"), bridge);
        }
        if ([translator respondsToSelector:sel_registerName("registerBridgeTokenDelegate:requestResolvingBehavior:cachedTreeClientType:forToken:")]) {
            ((void (*)(id, SEL, id, NSUInteger, NSUInteger, id))objc_msgSend)(
                translator,
                sel_registerName("registerBridgeTokenDelegate:requestResolvingBehavior:cachedTreeClientType:forToken:"),
                bridge, 0, 0, token
            );
        } else if ([translator respondsToSelector:sel_registerName("setBridgeDelegate:")]) {
            ((void (*)(id, SEL, id))objc_msgSend)(translator, sel_registerName("setBridgeDelegate:"), bridge);
        }

        NSMutableArray *out = [NSMutableArray array];
        SEL frontSel = sel_registerName("frontmostApplicationWithDisplayId:bridgeDelegateToken:");
        if ([translator respondsToSelector:frontSel]) {
            for (uint32_t disp = 0; disp <= 1 && out.count == 0; disp++) {
                id frontmost = ((id (*)(id, SEL, uint32_t, id))objc_msgSend)(translator, frontSel, disp, token);
                if (frontmost && [translator respondsToSelector:sel_registerName("macPlatformElementFromTranslation:")]) {
                    id macElem = ((id (*)(id, SEL, id))objc_msgSend)(
                        translator, sel_registerName("macPlatformElementFromTranslation:"), frontmost
                    );
                    if (macElem) {
                        collect_ax_element(macElem, out, 0);
                    }
                }
            }
        }

        if (out.count == 0) {
            NSString *devName = ((id (*)(id, SEL))objc_msgSend)(device, sel_registerName("name"));
            CGSize pts = get_device_screen_points(device);
            collect_axui_from_simulator(devName ?: @"", pts, out);
        }

        NSData *json = [NSJSONSerialization dataWithJSONObject:out options:0 error:nil];
        NSString *s = [[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding];
        return strdup(s ? s.UTF8String : "[]");
    }
}

void sim_free_str(char *p) {
    if (p) free(p);
}

void sim_sleep_ms(int32_t ms) {
    if (ms > 0) usleep((useconds_t)ms * 1000);
}

// MARK: - Slice-friendly C ABI wrappers (zero-unsafe for Blood `[u8]` / `mut [u8]`)

static char *dup_slice(const uint8_t *p, size_t n) {
    char *s = (char *)malloc(n + 1);
    if (!s) return NULL;
    if (n > 0) memcpy(s, p, n);
    s[n] = '\0';
    return s;
}

int32_t sim_devices_buf(uint8_t *buf, size_t len) {
    char *err = NULL;
    char *json = sim_list_devices_json(&err);
    if (err) free(err);
    if (!json) return -1;
    size_t n = strlen(json);
    if (n > len) n = len;
    if (n > 0) memcpy(buf, json, n);
    free(json);
    return (int32_t)n;
}

int32_t sim_tap_simple(const uint8_t *udid_p, size_t udid_n, double x, double y) {
    char *udid = dup_slice(udid_p, udid_n);
    if (!udid) return -1;
    char *err = NULL;
    int rc = sim_tap(udid, x, y, &err);
    if (err) free(err);
    free(udid);
    return (int32_t)rc;
}

int32_t sim_swipe_simple(const uint8_t *udid_p, size_t udid_n, double x1, double y1, double x2, double y2, int32_t steps, int32_t dur_ms) {
    char *udid = dup_slice(udid_p, udid_n);
    if (!udid) return -1;
    char *err = NULL;
    int rc = sim_swipe(udid, x1, y1, x2, y2, steps, dur_ms, &err);
    if (err) free(err);
    free(udid);
    return (int32_t)rc;
}

int32_t sim_button_simple(const uint8_t *udid_p, size_t udid_n, int32_t key_code) {
    char *udid = dup_slice(udid_p, udid_n);
    if (!udid) return -1;
    char *err = NULL;
    int rc = sim_button(udid, key_code, &err);
    if (err) free(err);
    free(udid);
    return (int32_t)rc;
}

int32_t sim_type_simple(const uint8_t *udid_p, size_t udid_n, const uint8_t *text_p, size_t text_n) {
    char *udid = dup_slice(udid_p, udid_n);
    char *text = dup_slice(text_p, text_n);
    if (!udid || !text) { free(udid); free(text); return -1; }
    char *err = NULL;
    int rc = sim_type(udid, text, &err);
    if (err) free(err);
    free(udid);
    free(text);
    return (int32_t)rc;
}

int32_t sim_describe_buf(const uint8_t *udid_p, size_t udid_n, uint8_t *buf, size_t len) {
    char *udid = dup_slice(udid_p, udid_n);
    if (!udid) return -1;
    char *err = NULL;
    char *json = sim_describe_ui_json(udid, &err);
    if (err) free(err);
    free(udid);
    if (!json) return -1;
    size_t n = strlen(json);
    if (n > len) n = len;
    if (n > 0) memcpy(buf, json, n);
    free(json);
    return (int32_t)n;
}

// MARK: - Native CoreGraphics Redline Proof Renderer (yubi proof)

static NSString *sample_median_hex(NSBitmapImageRep *rep, CGRect rPx) {
    NSInteger w = rep.pixelsWide;
    NSInteger h = rep.pixelsHigh;
    if (w <= 0 || h <= 0) return @"#000000";
    double pts[5][2] = {
        { rPx.origin.x + rPx.size.width * 0.12, rPx.origin.y + rPx.size.height * 0.50 },
        { rPx.origin.x + rPx.size.width * 0.88, rPx.origin.y + rPx.size.height * 0.50 },
        { rPx.origin.x + rPx.size.width * 0.50, rPx.origin.y + rPx.size.height * 0.14 },
        { rPx.origin.x + rPx.size.width * 0.50, rPx.origin.y + rPx.size.height * 0.86 },
        { rPx.origin.x + rPx.size.width * 0.20, rPx.origin.y + rPx.size.height * 0.20 },
    };
    int rs[5], gs[5], bs[5];
    for (int i = 0; i < 5; i++) {
        NSInteger px = (NSInteger)fmax(0, fmin(w - 1, pts[i][0]));
        NSInteger py = (NSInteger)fmax(0, fmin(h - 1, pts[i][1]));
        NSColor *c = [[rep colorAtX:px y:py] colorUsingColorSpace:[NSColorSpace sRGBColorSpace]];
        rs[i] = c ? (int)round(c.redComponent * 255.0) : 0;
        gs[i] = c ? (int)round(c.greenComponent * 255.0) : 0;
        bs[i] = c ? (int)round(c.blueComponent * 255.0) : 0;
    }
    // Simple bubble sort for 5 elements to get exact median
    for (int i = 0; i < 5; i++) {
        for (int j = i + 1; j < 5; j++) {
            if (rs[j] < rs[i]) { int t = rs[i]; rs[i] = rs[j]; rs[j] = t; }
            if (gs[j] < gs[i]) { int t = gs[i]; gs[i] = gs[j]; gs[j] = t; }
            if (bs[j] < bs[i]) { int t = bs[i]; bs[i] = bs[j]; bs[j] = t; }
        }
    }
    return [NSString stringWithFormat:@"#%02X%02X%02X", rs[2], gs[2], bs[2]];
}

static void draw_badge(NSString *text, CGPoint pt, NSColor *bg, NSColor *fg, CGFloat fontSize) {
    NSFont *font = [NSFont monospacedSystemFontOfSize:fontSize weight:NSFontWeightBold];
    NSDictionary *attrs = @{ NSFontAttributeName: font, NSForegroundColorAttributeName: fg };
    NSSize sz = [text sizeWithAttributes:attrs];
    CGFloat padX = fontSize * 0.45;
    CGFloat padY = fontSize * 0.22;
    CGRect box = CGRectMake(pt.x, pt.y, sz.width + padX * 2, sz.height + padY * 2);
    NSBezierPath *pill = [NSBezierPath bezierPathWithRoundedRect:box xRadius:fontSize * 0.35 yRadius:fontSize * 0.35];
    [bg setFill];
    [pill fill];
    [text drawAtPoint:CGPointMake(box.origin.x + padX, box.origin.y + padY) withAttributes:attrs];
}

int yubi_render_proof_png(
    const char *src_png,
    const char *dst_png,
    const char *elements_tsv,
    double screen_w_pts,
    double screen_h_pts,
    double unit_div,
    const char *unit_label,
    char **err_out
) {
    @autoreleasepool {
        NSString *srcPath = [NSString stringWithUTF8String:src_png];
        NSString *dstPath = [NSString stringWithUTF8String:dst_png];
        NSString *unit = [NSString stringWithUTF8String:(unit_label && unit_label[0]) ? unit_label : "pt"];
        double div = (unit_div > 0.1) ? unit_div : 1.0;

        NSData *srcData = [NSData dataWithContentsOfFile:srcPath];
        if (!srcData) {
            if (err_out) *err_out = strdup("Cannot read source PNG");
            return -1;
        }
        NSBitmapImageRep *srcRep = [NSBitmapImageRep imageRepWithData:srcData];
        if (!srcRep) {
            if (err_out) *err_out = strdup("Invalid source PNG");
            return -1;
        }

        NSInteger pxW = srcRep.pixelsWide;
        NSInteger pxH = srcRep.pixelsHigh;
        double rawW = (screen_w_pts > 10.0) ? screen_w_pts : (double)pxW;
        double rawH = (screen_h_pts > 10.0) ? screen_h_pts : (double)pxH;
        double scaleX = (double)pxW / rawW;
        double scaleY = (double)pxH / rawH;
        // Visual stroke/font scale relative to ~390-412 logical width
        CGFloat uiScale = (CGFloat)fmax(1.0, (double)pxW / 400.0);

        NSBitmapImageRep *outRep = [[NSBitmapImageRep alloc]
            initWithBitmapDataPlanes:NULL
                          pixelsWide:pxW
                          pixelsHigh:pxH
                       bitsPerSample:8
                     samplesPerPixel:4
                            hasAlpha:YES
                            isPlanar:NO
                      colorSpaceName:NSCalibratedRGBColorSpace
                         bytesPerRow:0
                        bitsPerPixel:0];
        if (!outRep) {
            if (err_out) *err_out = strdup("Failed allocating output bitmap");
            return -1;
        }

        NSGraphicsContext *baseCtx = [NSGraphicsContext graphicsContextWithBitmapImageRep:outRep];
        [NSGraphicsContext saveGraphicsState];
        [NSGraphicsContext setCurrentContext:baseCtx];
        [srcRep drawInRect:NSMakeRect(0, 0, pxW, pxH)];
        [NSGraphicsContext restoreGraphicsState];

        CGContextRef cg = baseCtx.CGContext;
        CGContextSaveGState(cg);
        CGContextTranslateCTM(cg, 0, (CGFloat)pxH);
        CGContextScaleCTM(cg, 1.0, -1.0);
        NSGraphicsContext *ctx = [NSGraphicsContext graphicsContextWithCGContext:cg flipped:YES];
        [NSGraphicsContext saveGraphicsState];
        [NSGraphicsContext setCurrentContext:ctx];

        NSString *tsv = [NSString stringWithUTF8String:elements_tsv ?: ""];
        NSArray<NSString *> *lines = [tsv componentsSeparatedByCharactersInSet:[NSCharacterSet newlineCharacterSet]];

        NSColor *redline = [NSColor colorWithSRGBRed:0.88 green:0.11 blue:0.28 alpha:0.92];
        NSColor *gapColor = [NSColor colorWithSRGBRed:0.05 green:0.65 blue:0.45 alpha:0.95];
        NSColor *badgeBg = [NSColor colorWithSRGBRed:0.07 green:0.09 blue:0.08 alpha:0.86];

        NSMutableArray<NSValue *> *rectsLog = [NSMutableArray array];
        NSInteger drawn = 0;

        for (NSString *line in lines) {
            if (line.length == 0) continue;
            NSArray<NSString *> *cols = [line componentsSeparatedByString:@"\t"];
            if (cols.count < 5) continue;
            NSArray<NSString *> *b = [cols[4] componentsSeparatedByString:@","];
            if (b.count != 4) continue;
            double x1 = [b[0] doubleValue];
            double y1 = [b[1] doubleValue];
            double x2 = [b[2] doubleValue];
            double y2 = [b[3] doubleValue];
            double wRaw = x2 - x1;
            double hRaw = y2 - y1;
            if (wRaw <= 2 || hRaw <= 2) continue;
            if (wRaw >= rawW * 0.96 && hRaw >= rawH * 0.80) continue;

            double xLog = x1 / div;
            double yLog = y1 / div;
            double wLog = wRaw / div;
            double hLog = hRaw / div;

            CGRect rPx = CGRectMake(x1 * scaleX, y1 * scaleY, wRaw * scaleX, hRaw * scaleY);
            [rectsLog addObject:[NSValue valueWithRect:NSMakeRect(xLog, yLog, wLog, hLog)]];

            // Outline-only bounding box (0% fill so original UI colors stay 100% accurate!)
            NSBezierPath *box = [NSBezierPath bezierPathWithRect:rPx];
            [box setLineWidth:1.25 * uiScale];
            [redline setStroke];
            [box stroke];

            // Left edge margin guide (logical dp/pt between 4 and 48)
            if (xLog >= 4.0 && xLog <= 48.0) {
                NSBezierPath *mLine = [NSBezierPath bezierPath];
                CGFloat midY = rPx.origin.y + rPx.size.height * 0.5;
                [mLine moveToPoint:CGPointMake(0, midY)];
                [mLine lineToPoint:CGPointMake(rPx.origin.x, midY)];
                CGFloat dash[2] = { 3.0 * uiScale, 2.0 * uiScale };
                [mLine setLineDash:dash count:2 phase:0];
                [mLine setLineWidth:1.1 * uiScale];
                [gapColor setStroke];
                [mLine stroke];
                draw_badge([NSString stringWithFormat:@"%.0f%@", xLog, unit],
                           CGPointMake(2 * uiScale, midY - 6 * uiScale),
                           gapColor, [NSColor whiteColor], 7.5 * uiScale);
            }

            // Show sampled median #HEX only for interactive/surface elements (not plain transparent text)
            NSString *role = cols[1];
            BOOL showHex = [role isEqualToString:@"button"] || [role isEqualToString:@"input"] || (wLog >= 120.0 && hLog >= 40.0);
            NSString *tag = showHex
                ? [NSString stringWithFormat:@"%@ %.0f×%.0f%@ %@", cols[0], wLog, hLog, unit, sample_median_hex(srcRep, rPx)]
                : [NSString stringWithFormat:@"%@ %.0f×%.0f%@", cols[0], wLog, hLog, unit];

            CGFloat badgeY = rPx.origin.y - 14.0 * uiScale;
            if (badgeY < 4.0 * uiScale) badgeY = rPx.origin.y + 3.0 * uiScale;
            draw_badge(tag, CGPointMake(rPx.origin.x, badgeY), badgeBg, [NSColor whiteColor], 8.0 * uiScale);
            drawn++;
        }

        // Accurate sibling-only vertical gap callouts (must overlap horizontally & have comparable width)
        for (NSUInteger i = 1; i < rectsLog.count; i++) {
            NSRect prev = [rectsLog[i - 1] rectValue];
            NSRect curr = [rectsLog[i] rectValue];
            double overlapX = fmin(prev.origin.x + prev.size.width, curr.origin.x + curr.size.width)
                            - fmax(prev.origin.x, curr.origin.x);
            double minW = fmin(prev.size.width, curr.size.width);
            double gap = curr.origin.y - (prev.origin.y + prev.size.height);
            if (overlapX > minW * 0.5 && gap >= 4.0 && gap <= 64.0) {
                CGFloat gx = (CGFloat)((curr.origin.x + curr.size.width * 0.5) * div * scaleX);
                CGFloat gy1 = (CGFloat)((prev.origin.y + prev.size.height) * div * scaleY);
                CGFloat gy2 = (CGFloat)(curr.origin.y * div * scaleY);
                NSBezierPath *gLine = [NSBezierPath bezierPath];
                [gLine moveToPoint:CGPointMake(gx, gy1)];
                [gLine lineToPoint:CGPointMake(gx, gy2)];
                [gLine setLineWidth:1.4 * uiScale];
                [gapColor setStroke];
                [gLine stroke];
                draw_badge([NSString stringWithFormat:@"%.0f%@", gap, unit],
                           CGPointMake(gx + 4 * uiScale, (gy1 + gy2) * 0.5 - 6 * uiScale),
                           gapColor, [NSColor whiteColor], 8.0 * uiScale);
            }
        }

        // Top watermark pill in exact logical dp/pt
        NSString *hdr = [NSString stringWithFormat:@"yubi proof · %.0f×%.0f%@ · %ld elems", rawW / div, rawH / div, unit, (long)drawn];
        draw_badge(hdr, CGPointMake(10 * uiScale, 8 * uiScale), redline, [NSColor whiteColor], 9.5 * uiScale);

        [NSGraphicsContext restoreGraphicsState];
        CGContextRestoreGState(cg);

        NSData *pngData = [outRep representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (!pngData || ![pngData writeToFile:dstPath atomically:YES]) {
            if (err_out) *err_out = strdup("Failed writing proof PNG");
            return -1;
        }
        return (int)drawn;
    }
}
