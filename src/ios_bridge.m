#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <IOSurface/IOSurface.h>
#import <zlib.h>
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

// MARK: - Global cached handles (makes daemon & MCP mode zero-overhead after first call)

static BOOL g_csLoaded = NO;
static BOOL g_hidLoaded = NO;
static BOOL g_axLoaded = NO;
static IndigoMouseFn g_indigoMouse = NULL;
static IndigoButtonFn g_indigoButton = NULL;
static IndigoKeyboardFn g_indigoKeyboard = NULL;
static id g_serviceContext = nil;
static id g_deviceSet = nil;
static NSMutableDictionary<NSString *, id> *g_devices = nil;
static NSMutableDictionary<NSString *, NSValue *> *g_ptsCache = nil;
static NSMutableDictionary<NSString *, id> *g_hidClients = nil;
static NSMutableDictionary<NSString *, id> *g_displaySurfaces = nil;
static NSMutableDictionary<NSString *, NSUUID *> *g_displayTokens = nil;

static BOOL ensure_core_simulator(char **err_out) {
    if (g_csLoaded) return YES;

    void *cs = dlopen("/Library/Developer/PrivateFrameworks/CoreSimulator.framework/CoreSimulator", RTLD_NOW);
    if (!cs) {
        if (err_out) *err_out = strdup("Failed to dlopen CoreSimulator.framework");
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

    g_devices = [NSMutableDictionary dictionary];
    g_ptsCache = [NSMutableDictionary dictionary];
    g_hidClients = [NSMutableDictionary dictionary];
    g_displaySurfaces = [NSMutableDictionary dictionary];
    g_displayTokens = [NSMutableDictionary dictionary];
    g_csLoaded = YES;
    return YES;
}

static BOOL ensure_hid(char **err_out) {
    if (!ensure_core_simulator(err_out)) return NO;
    if (g_hidLoaded) return YES;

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

    g_indigoMouse = (IndigoMouseFn)dlsym(sk, "IndigoHIDMessageForMouseNSEvent");
    g_indigoButton = (IndigoButtonFn)dlsym(sk, "IndigoHIDMessageForButton");
    g_indigoKeyboard = (IndigoKeyboardFn)dlsym(sk, "IndigoHIDMessageForKeyboardArbitrary");
    if (!g_indigoMouse) {
        if (err_out) *err_out = strdup("IndigoHIDMessageForMouseNSEvent symbol not found");
        return NO;
    }

    g_hidLoaded = YES;
    return YES;
}

static BOOL ensure_ax(char **err_out) {
    if (!ensure_core_simulator(err_out)) return NO;
    if (g_axLoaded) return YES;
    dlopen("/System/Library/PrivateFrameworks/AccessibilityPlatformTranslation.framework/AccessibilityPlatformTranslation", RTLD_NOW);
    g_axLoaded = YES;
    return YES;
}

static id get_device_set(char **err_out) {
    if (g_deviceSet) return g_deviceSet;
    NSError *err = nil;
    SEL setSel = sel_registerName("defaultDeviceSetWithError:");
    id deviceSet = ((id (*)(id, SEL, NSError **))objc_msgSend)(g_serviceContext, setSel, &err);
    if (!deviceSet && err_out) {
        NSString *msg = err ? err.localizedDescription : @"defaultDeviceSetWithError failed";
        *err_out = strdup(msg.UTF8String);
    }
    g_deviceSet = deviceSet;
    return deviceSet;
}

static id find_device(const char *udid_c, char **err_out) {
    NSString *key = [NSString stringWithUTF8String:udid_c];
    id cached = g_devices[key];
    if (cached) return cached;

    id deviceSet = get_device_set(err_out);
    if (!deviceSet) return nil;

    SEL mapSel = sel_registerName("devicesByUDID");
    NSDictionary *byUDID = ((id (*)(id, SEL))objc_msgSend)(deviceSet, mapSel);
    NSUUID *uuid = [[NSUUID alloc] initWithUUIDString:key];
    id device = uuid ? byUDID[uuid] : nil;
    if (!device) {
        // Refresh deviceSet once in case a simulator was newly cloned/created
        g_deviceSet = nil;
        deviceSet = get_device_set(err_out);
        if (deviceSet) {
            byUDID = ((id (*)(id, SEL))objc_msgSend)(deviceSet, mapSel);
            device = uuid ? byUDID[uuid] : nil;
        }
    }
    if (!device) {
        if (err_out) {
            NSString *msg = [NSString stringWithFormat:@"Simulator UDID not found: %s", udid_c];
            *err_out = strdup(msg.UTF8String);
        }
        return nil;
    }
    g_devices[key] = device;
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

static CGSize get_cached_screen_points(const char *udid_c, id device) {
    NSString *key = [NSString stringWithUTF8String:udid_c];
    NSValue *v = g_ptsCache[key];
    if (v) return v.sizeValue;
    CGSize pts = get_device_screen_points(device);
    g_ptsCache[key] = [NSValue valueWithSize:pts];
    return pts;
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

static BOOL send_hid_message_async(id client, void *msg, char **err_out) {
    if (!msg) {
        if (err_out) *err_out = strdup("IndigoHIDMessage returned NULL");
        return NO;
    }
    dispatch_queue_t q = dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE, 0);
    SEL sendSel = sel_registerName("sendWithMessage:freeWhenDone:completionQueue:completion:");
    void (^completion)(NSError *) = ^(NSError *e) { (void)e; };
    ((void (*)(id, SEL, void *, BOOL, dispatch_queue_t, id))objc_msgSend)(
        client, sendSel, msg, YES, q, completion
    );
    return YES;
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

int sim_prewarm(const char *udid, char **err_out) {
    @autoreleasepool {
        if (!ensure_hid(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        (void)get_cached_screen_points(udid, device);
        id client = get_hid_client(udid, device, err_out);
        return client ? 0 : -1;
    }
}

char *sim_list_devices_json(char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return NULL;
        id deviceSet = get_device_set(err_out);
        if (!deviceSet) return NULL;

        NSArray *devices = ((id (*)(id, SEL))objc_msgSend)(deviceSet, sel_registerName("devices"));
        NSMutableArray *out = [NSMutableArray arrayWithCapacity:devices.count];
        for (id dev in devices) {
            NSUUID *udid = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("UDID"));
            NSString *name = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("name"));
            NSString *stateStr = ((id (*)(id, SEL))objc_msgSend)(dev, sel_registerName("stateString"));
            NSString *udidStr = udid ? udid.UUIDString : @"";
            CGSize pts = udidStr.length > 0 ? get_cached_screen_points(udidStr.UTF8String, dev) : get_device_screen_points(dev);
            [out addObject:@{
                @"udid": udidStr,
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
        if (!ensure_hid(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        CGSize pts = get_cached_screen_points(udid, device);
        CGPoint pt = CGPointMake(x, y);

        void *downMsg = g_indigoMouse(&pt, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DOWN, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, downMsg, err_out)) return -1;

        usleep(35000); // 35ms press hold clears UIKit UIScrollView delaysContentTouches reliably

        void *upMsg = g_indigoMouse(&pt, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_UP, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, upMsg, err_out)) return -1;

        return 0;
    }
}

int sim_swipe(const char *udid, double x1, double y1, double x2, double y2, int steps, int duration_ms, char **err_out) {
    @autoreleasepool {
        if (!ensure_hid(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        if (steps < 2) steps = 8;
        if (duration_ms < 160) duration_ms = 200;
        CGSize pts = get_cached_screen_points(udid, device);

        CGPoint pStart = CGPointMake(x1, y1);
        void *downMsg = g_indigoMouse(&pStart, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DOWN, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, downMsg, err_out)) return -1;

        useconds_t step_us = (useconds_t)((duration_ms * 1000) / steps);
        if (step_us < 18000) step_us = 18000;
        for (int i = 1; i <= steps; i++) {
            usleep(step_us);
            double t = (double)i / (double)steps;
            CGPoint p = CGPointMake(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
            void *dragMsg = g_indigoMouse(&p, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_DRAG, 0, pts.width, pts.height, pts.height);
            if (!dragMsg) continue;
            if (!send_hid_message_sync(client, dragMsg, err_out)) return -1;
        }

        usleep(18000);
        CGPoint pEnd = CGPointMake(x2, y2);
        void *upMsg = g_indigoMouse(&pEnd, NULL, INDIGO_TARGET_HARDWARE, INDIGO_TOUCH_UP, 0, pts.width, pts.height, pts.height);
        if (!send_hid_message_sync(client, upMsg, err_out)) return -1;
        return 0;
    }
}

int sim_button(const char *udid, int key_code, char **err_out) {
    @autoreleasepool {
        if (!ensure_hid(err_out)) return -1;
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
        usleep(25000);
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
        if (!ensure_hid(err_out)) return -1;
        if (!g_indigoKeyboard) {
            if (err_out) *err_out = strdup("IndigoHIDMessageForKeyboardArbitrary not found");
            return -1;
        }
        id device = find_device(udid, err_out);
        if (!device) return -1;
        id client = get_hid_client(udid, device, err_out);
        if (!client) return -1;

        size_t len = strlen(text);
        for (size_t i = 0; i < len; i++) {
            BOOL shift = NO;
            uint32_t code = ascii_to_usb_hid(text[i], &shift);
            if (code == 0) continue;
            if (shift) {
                void *sd = g_indigoKeyboard(0xE1, INDIGO_KEY_DOWN);
                if (!send_hid_message_sync(client, sd, err_out)) return -1;
            }
            void *kd = g_indigoKeyboard(code, INDIGO_KEY_DOWN);
            if (!send_hid_message_sync(client, kd, err_out)) return -1;
            usleep(10000);
            void *ku = g_indigoKeyboard(code, INDIGO_KEY_UP);
            if (!send_hid_message_sync(client, ku, err_out)) return -1;
            if (shift) {
                void *su = g_indigoKeyboard(0xE1, INDIGO_KEY_UP);
                if (!send_hid_message_sync(client, su, err_out)) return -1;
            }
            usleep(10000);
        }
        return 0;
    }
}

// MARK: - Direct CoreSimulator App Lifecycle & URL (ZERO xcrun simctl fork/exec!)

char *sim_list_apps_text(const char *udid, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return NULL;
        id device = find_device(udid, err_out);
        if (!device) return NULL;

        NSError *err = nil;
        SEL sel = sel_registerName("installedAppsWithError:");
        NSDictionary *apps = ((id (*)(id, SEL, NSError **))objc_msgSend)(device, sel, &err);
        if (!apps) {
            NSString *msg = err ? err.localizedDescription : @"installedAppsWithError failed";
            if (err_out) *err_out = strdup(msg.UTF8String);
            return NULL;
        }
        NSMutableArray<NSString *> *ids = [NSMutableArray array];
        for (id k in apps) {
            if ([k isKindOfClass:[NSString class]]) {
                NSString *bid = (NSString *)k;
                if (![bid hasPrefix:@"com.apple."]) {
                    [ids addObject:bid];
                }
            }
        }
        [ids sortUsingSelector:@selector(compare:)];
        NSString *joined = ids.count > 0 ? [ids componentsJoinedByString:@"\n"] : @"(no 3rd-party apps installed)";
        return strdup(joined.UTF8String);
    }
}

int sim_launch_app(const char *udid, const char *bundle_id, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;

        NSString *bid = [NSString stringWithUTF8String:bundle_id];
        NSError *err = nil;
        SEL sel = sel_registerName("launchApplicationWithID:options:error:");
        pid_t pid = ((pid_t (*)(id, SEL, id, id, NSError **))objc_msgSend)(device, sel, bid, @{}, &err);
        if (pid <= 0 && err) {
            if (err_out) *err_out = strdup(err.localizedDescription.UTF8String);
            return -1;
        }
        return 0;
    }
}

int sim_terminate_app(const char *udid, const char *bundle_id, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;

        NSString *bid = [NSString stringWithUTF8String:bundle_id];
        NSError *err = nil;
        SEL sel = sel_registerName("terminateApplicationWithID:error:");
        BOOL ok = ((BOOL (*)(id, SEL, id, NSError **))objc_msgSend)(device, sel, bid, &err);
        if (!ok && err) {
            if (err_out) *err_out = strdup(err.localizedDescription.UTF8String);
            return -1;
        }
        return 0;
    }
}

int sim_open_url(const char *udid, const char *url_c, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;

        NSURL *url = [NSURL URLWithString:[NSString stringWithUTF8String:url_c]];
        if (!url) {
            if (err_out) *err_out = strdup("Invalid URL");
            return -1;
        }
        NSError *err = nil;
        SEL sel = sel_registerName("openURL:error:");
        BOOL ok = ((BOOL (*)(id, SEL, id, NSError **))objc_msgSend)(device, sel, url, &err);
        if (!ok) {
            NSString *msg = err ? err.localizedDescription : @"openURL failed";
            if (err_out) *err_out = strdup(msg.UTF8String);
            return -1;
        }
        return 0;
    }
}

static void write_be32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)((v >> 24) & 0xFF);
    p[1] = (uint8_t)((v >> 16) & 0xFF);
    p[2] = (uint8_t)((v >> 8) & 0xFF);
    p[3] = (uint8_t)(v & 0xFF);
}

static BOOL write_png_chunk(FILE *fp, const char type[4], const uint8_t *data, uint32_t len) {
    uint8_t hdr[8];
    write_be32(hdr, len);
    memcpy(hdr + 4, type, 4);
    if (fwrite(hdr, 1, 8, fp) != 8) return NO;
    if (len > 0 && fwrite(data, 1, len, fp) != len) return NO;
    uLong crc = crc32(0L, Z_NULL, 0);
    crc = crc32(crc, (const Bytef *)type, 4);
    if (len > 0) crc = crc32(crc, (const Bytef *)data, len);
    uint8_t crc_be[4];
    write_be32(crc_be, (uint32_t)crc);
    return fwrite(crc_be, 1, 4, fp) == 4;
}

static BOOL encode_surface_png(IOSurfaceRef surf, const char *out_path, char **err_out) {
    if (IOSurfaceLock(surf, kIOSurfaceLockReadOnly, NULL) != kIOReturnSuccess) {
        if (err_out) *err_out = strdup("IOSurfaceLock failed");
        return NO;
    }
    size_t w = IOSurfaceGetWidth(surf);
    size_t h = IOSurfaceGetHeight(surf);
    size_t bpr = IOSurfaceGetBytesPerRow(surf);
    size_t bpe = IOSurfaceGetBytesPerElement(surf);
    OSType fmt = IOSurfaceGetPixelFormat(surf);
    const uint8_t *base = (const uint8_t *)IOSurfaceGetBaseAddress(surf);

    if (!base || w == 0 || h == 0 || bpe != 4) {
        IOSurfaceUnlock(surf, kIOSurfaceLockReadOnly, NULL);
        if (err_out) *err_out = strdup("Unsupported IOSurface pixel format");
        return NO;
    }

    BOOL is_rgba = (fmt == 'RGBA' || fmt == 'ABGR');
    size_t stride = 1 + w * 3;
    size_t raw_len = stride * h;
    uint8_t *raw = (uint8_t *)malloc(raw_len);
    if (!raw) {
        IOSurfaceUnlock(surf, kIOSurfaceLockReadOnly, NULL);
        if (err_out) *err_out = strdup("OOM allocating raw scanlines");
        return NO;
    }

    for (size_t y = 0; y < h; y++) {
        const uint8_t *src = base + y * bpr;
        uint8_t *dst = raw + y * stride;
        dst[0] = 0; // PNG filter type None (fastest deflate)
        uint8_t *d = dst + 1;
        if (is_rgba) {
            for (size_t x = 0; x < w; x++) {
                d[0] = src[0];
                d[1] = src[1];
                d[2] = src[2];
                d += 3;
                src += 4;
            }
        } else {
            // CoreSimulator standard 32BGRA
            for (size_t x = 0; x < w; x++) {
                d[0] = src[2];
                d[1] = src[1];
                d[2] = src[0];
                d += 3;
                src += 4;
            }
        }
    }
    IOSurfaceUnlock(surf, kIOSurfaceLockReadOnly, NULL);

    uLong bound = compressBound((uLong)raw_len);
    uint8_t *comp = (uint8_t *)malloc(bound);
    if (!comp) {
        free(raw);
        if (err_out) *err_out = strdup("OOM allocating zlib buffer");
        return NO;
    }

    z_stream zs;
    memset(&zs, 0, sizeof(zs));
    if (deflateInit(&zs, Z_BEST_SPEED) != Z_OK) {
        free(raw);
        free(comp);
        if (err_out) *err_out = strdup("deflateInit failed");
        return NO;
    }
    zs.next_in = (Bytef *)raw;
    zs.avail_in = (uInt)raw_len;
    zs.next_out = (Bytef *)comp;
    zs.avail_out = (uInt)bound;
    int zrc = deflate(&zs, Z_FINISH);
    uLong comp_len = zs.total_out;
    deflateEnd(&zs);
    free(raw);

    if (zrc != Z_STREAM_END) {
        free(comp);
        if (err_out) *err_out = strdup("zlib deflate failed");
        return NO;
    }

    FILE *fp = fopen(out_path, "wb");
    if (!fp) {
        free(comp);
        if (err_out) *err_out = strdup("fopen output PNG failed");
        return NO;
    }
    static const uint8_t sig[8] = {137, 80, 78, 71, 13, 10, 26, 10};
    uint8_t ihdr[13];
    write_be32(ihdr, (uint32_t)w);
    write_be32(ihdr + 4, (uint32_t)h);
    ihdr[8] = 8; // bit depth
    ihdr[9] = 2; // RGB
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;

    BOOL ok = (fwrite(sig, 1, 8, fp) == 8)
        && write_png_chunk(fp, "IHDR", ihdr, 13)
        && write_png_chunk(fp, "IDAT", comp, (uint32_t)comp_len)
        && write_png_chunk(fp, "IEND", NULL, 0);
    fclose(fp);
    free(comp);
    if (!ok && err_out) *err_out = strdup("Failed writing PNG file");
    return ok;
}

static IOSurfaceRef extract_surface_from_obj(id obj) {
    if (!obj) return NULL;
    if (CFGetTypeID((__bridge CFTypeRef)obj) == IOSurfaceGetTypeID()) {
        return (__bridge IOSurfaceRef)obj;
    }
    if ([obj isKindOfClass:[NSDictionary class]]) {
        NSDictionary *d = (NSDictionary *)obj;
        id cand = d[@"framebufferSurface"] ?: d[@"maskedFramebufferSurface"] ?: d[@"ioSurface"];
        if (cand && CFGetTypeID((__bridge CFTypeRef)cand) == IOSurfaceGetTypeID()) {
            return (__bridge IOSurfaceRef)cand;
        }
        for (id v in d.allValues) {
            if (CFGetTypeID((__bridge CFTypeRef)v) == IOSurfaceGetTypeID()) {
                return (__bridge IOSurfaceRef)v;
            }
        }
    }
    return NULL;
}

static IOSurfaceRef get_display_surface(const char *udid_c, id device, const char *display_c, char **err_out) {
    NSString *disp = (display_c && display_c[0]) ? [NSString stringWithUTF8String:display_c] : @"primary";
    NSString *cacheKey = [NSString stringWithFormat:@"%s:%@", udid_c, disp];

    // Fast path: cached active display descriptor (calling framebufferSurface is <0.05ms & always fresh!)
    id cachedDesc = g_displaySurfaces[cacheKey];
    if (cachedDesc) {
        id obj = ((id (*)(id, SEL))objc_msgSend)(cachedDesc, sel_registerName("framebufferSurface"));
        IOSurfaceRef s = extract_surface_from_obj(obj);
        if (s && IOSurfaceGetWidth(s) > 0 && IOSurfaceGetHeight(s) > 0) {
            return s;
        }
        [g_displaySurfaces removeObjectForKey:cacheKey];
    }

    if (![device respondsToSelector:sel_registerName("io")]) {
        if (err_out) *err_out = strdup("SimDevice does not respond to io");
        return NULL;
    }
    id io = ((id (*)(id, SEL))objc_msgSend)(device, sel_registerName("io"));
    if (!io || ![io respondsToSelector:sel_registerName("ioPorts")]) {
        if (err_out) *err_out = strdup("SimDeviceIOClient unavailable");
        return NULL;
    }

    BOOL wantSecondary = [disp isEqualToString:@"secondary"] || [disp isEqualToString:@"external"] || [disp isEqualToString:@"1"];
    NSArray *ports = ((id (*)(id, SEL))objc_msgSend)(io, sel_registerName("ioPorts"));

    NSMutableArray *activePrimary = [NSMutableArray array];
    NSMutableArray *activeSecondary = [NSMutableArray array];
    for (id port in ports) {
        if (![port respondsToSelector:sel_registerName("portIdentifier")]) continue;
        id pid = ((id (*)(id, SEL))objc_msgSend)(port, sel_registerName("portIdentifier"));
        if (![[pid description] isEqualToString:@"com.apple.framebuffer.display"]) continue;
        id desc = ((id (*)(id, SEL))objc_msgSend)(port, sel_registerName("descriptor"));
        if (!desc || ![desc respondsToSelector:sel_registerName("framebufferSurface")]) continue;

        id fb = ((id (*)(id, SEL))objc_msgSend)(desc, sel_registerName("framebufferSurface"));
        IOSurfaceRef s = extract_surface_from_obj(fb);
        if (!s || IOSurfaceGetWidth(s) == 0 || IOSurfaceGetHeight(s) == 0) continue;

        unsigned short dcls = 0;
        if ([desc respondsToSelector:sel_registerName("state")]) {
            id st = ((id (*)(id, SEL))objc_msgSend)(desc, sel_registerName("state"));
            if (st && [st respondsToSelector:sel_registerName("displayClass")]) {
                dcls = ((unsigned short (*)(id, SEL))objc_msgSend)(st, sel_registerName("displayClass"));
            }
        }
        if (dcls == 0) {
            [activePrimary addObject:desc];
        } else {
            [activeSecondary addObject:desc];
        }
    }

    id chosen = nil;
    if (wantSecondary) {
        chosen = activeSecondary.firstObject ?: (activePrimary.count > 1 ? activePrimary[1] : activePrimary.firstObject);
    } else {
        chosen = activePrimary.firstObject ?: activeSecondary.firstObject;
    }
    if (!chosen) {
        if (err_out) *err_out = strdup("No active IOSurface available on SimDevice display port");
        return NULL;
    }

    g_displaySurfaces[cacheKey] = chosen;
    id fb = ((id (*)(id, SEL))objc_msgSend)(chosen, sel_registerName("framebufferSurface"));
    return extract_surface_from_obj(fb);
}

int sim_screenshot(const char *udid, const char *out_path, const char *display_name, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;
        IOSurfaceRef surf = get_display_surface(udid, device, display_name, err_out);
        if (!surf) return -1;
        return encode_surface_png(surf, out_path, err_out) ? 0 : -1;
    }
}

int sim_install_app(const char *udid, const char *app_path_c, char **err_out) {
    @autoreleasepool {
        if (!ensure_core_simulator(err_out)) return -1;
        id device = find_device(udid, err_out);
        if (!device) return -1;

        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:app_path_c]];
        NSError *err = nil;
        SEL sel = sel_registerName("installApplication:withOptions:error:");
        BOOL ok = ((BOOL (*)(id, SEL, id, id, NSError **))objc_msgSend)(device, sel, url, @{}, &err);
        if (!ok) {
            NSString *msg = err ? err.localizedDescription : @"installApplication failed";
            if (err_out) *err_out = strdup(msg.UTF8String);
            return -1;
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
        if (!ensure_ax(err_out)) return NULL;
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
