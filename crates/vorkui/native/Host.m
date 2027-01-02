#import "Host.h"

@interface VKApplicationDelegate : NSObject <NSApplicationDelegate>
@end

@implementation VKApplicationDelegate

- (void)applicationDidFinishLaunching:(NSNotification *)notification {
    vk_launch();
}

- (BOOL)applicationShouldHandleReopen:(NSApplication *)app hasVisibleWindows:(BOOL)visible {
    vk_reopen();
    return NO;
}

- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)app {
    vk_terminate();
    return NSTerminateCancel;
}

- (void)invoke:(NSMenuItem *)item {
    NSResponder *responder = NSApp.keyWindow.firstResponder;
    if ([item.representedObject isKindOfClass:NSString.class] && responder &&
        responder != NSApp.keyWindow.contentView &&
        [responder tryToPerform:NSSelectorFromString(item.representedObject) with:item])
        return;
    vk_command(item.tag);
}

@end

void vk_run(void) {
    @autoreleasepool {
        NSApplication *app = NSApplication.sharedApplication;
        VKApplicationDelegate *delegate __attribute__((objc_precise_lifetime)) =
            VKApplicationDelegate.new;
        app.delegate = delegate;
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSWindow setAllowsAutomaticWindowTabbing:NO];
        [app run];
        app.delegate = nil;
    }
}

void vk_end(void) {
    [NSApp stop:nil];
    [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                        location:NSZeroPoint
                                   modifierFlags:0
                                       timestamp:0
                                    windowNumber:0
                                         context:nil
                                         subtype:0
                                           data1:0
                                           data2:0]
             atStart:YES];
}

void vk_activate(bool all) {
    if (all)
        [NSApp activateIgnoringOtherApps:YES];
    else
        [NSApp activate];
}

void vk_hide(void) {
    [NSApp hide:nil];
}

void vk_hide_others(void) {
    [NSApp hideOtherApplications:nil];
}

void vk_show_others(void) {
    [NSApp unhideAllApplications:nil];
}

void vk_url(const char *url) {
    NSURL *target = [NSURL URLWithString:[NSString stringWithUTF8String:url]];
    if (target) [NSWorkspace.sharedWorkspace openURL:target];
}

void vk_reveal(const char *path) {
    NSURL *target = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path]];
    [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[ target ]];
}

bool vk_screen(VKRect *visible) {
    NSScreen *screen = NSScreen.mainScreen;
    if (!screen) return false;
    NSRect frame = screen.visibleFrame;
    *visible = (VKRect){frame.origin.x, frame.origin.y, frame.size.width, frame.size.height};
    return true;
}

static NSMenu *VKMenu(NSString *name, NSArray *entries) {
    NSMenu *menu = [[NSMenu alloc] initWithTitle:name];
    for (NSDictionary *entry in entries) {
        NSString *title = entry[@"name"];
        if (!title) {
            [menu addItem:NSMenuItem.separatorItem];
        } else if (entry[@"children"]) {
            NSMenuItem *item = [menu addItemWithTitle:title action:NULL keyEquivalent:@""];
            item.submenu = VKMenu(title, entry[@"children"]);
            if ([entry[@"services"] boolValue]) NSApp.servicesMenu = item.submenu;
            if ([title isEqualToString:@"Window"]) NSApp.windowsMenu = item.submenu;
            if ([title isEqualToString:@"Help"]) NSApp.helpMenu = item.submenu;
        } else {
            NSMenuItem *item = [menu addItemWithTitle:title
                                               action:@selector(invoke:)
                                        keyEquivalent:entry[@"key"]];
            NSUInteger flags = [entry[@"modifiers"] unsignedIntegerValue];
            item.keyEquivalentModifierMask = ((flags & 1) ? NSEventModifierFlagCommand : 0) |
                                             ((flags & 2) ? NSEventModifierFlagOption : 0) |
                                             ((flags & 4) ? NSEventModifierFlagControl : 0) |
                                             ((flags & 8) ? NSEventModifierFlagShift : 0);
            item.tag = [entry[@"index"] integerValue];
            item.target = NSApp.delegate;
            item.representedObject = entry[@"edit"];
            item.state = [entry[@"checked"] boolValue] ? NSControlStateValueOn : NSControlStateValueOff;
        }
    }
    return menu;
}

void vk_menu(const char *json) {
    NSData *data = [NSData dataWithBytes:json length:strlen(json)];
    NSArray *entries = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
    NSApp.mainMenu = VKMenu(@"", entries);
}

typedef struct {
    float barHeight, diameter, margin, spacing;
} VKTrafficLights;

// Parts of QuartzCore that AppKit's own materials are made of.
@interface CALayer (VKBackdrop)
@property BOOL windowServerAware;
@end
@interface NSObject (VKFilter)
+ (id)filterWithType:(NSString *)type;
@end

@interface VKHost : NSObject <NSWindowDelegate>
@property(nonatomic, strong) NSWindow *window;
@property(nonatomic, strong) VKSurface *surface;
@property(nonatomic, strong) NSVisualEffectView *blur;
@property(nonatomic, strong) NSView *backdrop;
@property(nonatomic, strong) CADisplayLink *link;
@property(nonatomic) VKTrafficLights lights;
@property(nonatomic) CGFloat uiScale;
@property(nonatomic) BOOL statePending;
@property(nonatomic) BOOL dirty;
@property(nonatomic) BOOL closing;
@end

@implementation VKHost

- (void)pin {
    if (_lights.barHeight <= 0 || (_window.styleMask & NSWindowStyleMaskFullScreen)) return;
    NSView *bar = [_window standardWindowButton:NSWindowCloseButton].superview;
    NSView *container = bar.superview;
    if (!container.superview) return;
    CGFloat target = _lights.barHeight * _uiScale;
    CGFloat size = _lights.diameter;
    CGFloat bottom = (size - target) / 2;
    NSWindowButton kinds[] = {NSWindowCloseButton, NSWindowMiniaturizeButton, NSWindowZoomButton};
    for (int i = 0; i < 3; ++i) {
        NSButton *button = [_window standardWindowButton:kinds[i]];
        NSView *parent = button.superview;
        if (!parent) continue;
        // AppKit can replace its buttons on a fullscreen transition.
        NSLayoutConstraint *vertical = nil;
        for (NSLayoutConstraint *c in parent.constraints) {
            if (c.firstItem == button && [c.identifier isEqualToString:@"vorkui.light.bottom"]) {
                vertical = c;
                break;
            }
        }
        if (vertical) {
            if (vertical.constant != bottom) vertical.constant = bottom;
            continue;
        }
        button.translatesAutoresizingMaskIntoConstraints = NO;
        CGFloat left = _lights.margin + i * (size + _lights.spacing);
        vertical = [button.bottomAnchor constraintEqualToAnchor:parent.bottomAnchor constant:bottom];
        vertical.identifier = @"vorkui.light.bottom";
        [NSLayoutConstraint activateConstraints:@[
            [button.widthAnchor constraintEqualToConstant:size],
            [button.heightAnchor constraintEqualToConstant:size],
            [button.leadingAnchor constraintEqualToAnchor:parent.leadingAnchor constant:left],
            vertical
        ]];
    }
    NSRect frame = container.frame;
    CGFloat delta = target - frame.size.height;
    if (fabs(delta) > 0.01) {
        if (!container.superview.isFlipped) frame.origin.y -= delta;
        frame.size.height = target;
        container.frame = frame;
    }
}

- (void)reportState {
    if (_statePending || _closing) return;
    _statePending = YES;
    dispatch_async(dispatch_get_main_queue(), ^{
        self.statePending = NO;
        if (self.closing) return;
        NSWindow *window = self.window;
        NSSize extent = self.surface.bounds.size;
        BOOL visible = window.isVisible && !window.isMiniaturized &&
                       (window.occlusionState & NSWindowOcclusionStateVisible) != 0;
        vk_state(self.surface.identity, extent.width, extent.height, window.backingScaleFactor,
                 window.keyWindow, visible);
    });
}

- (void)drawSoon {
    if (_closing || _dirty) return;
    _dirty = YES;
    dispatch_async(dispatch_get_main_queue(), ^{
        if (self.closing) return;
        self.dirty = NO;
        vk_frame(self.surface.identity);
    });
}

- (void)tick:(CADisplayLink *)link {
    link.paused = YES;
    if (!_closing && !_dirty) vk_frame(_surface.identity);
}

- (void)animate {
    if (!_link) {
        _link = [_surface displayLinkWithTarget:self selector:@selector(tick:)];
        [_link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
    }
    _link.paused = NO;
}

- (BOOL)windowShouldClose:(NSWindow *)sender {
    vk_request_close(_surface.identity);
    return NO;
}

- (void)windowDidBecomeKey:(NSNotification *)n {
    [self pin];
    [self reportState];
}

- (void)windowDidResignKey:(NSNotification *)n {
    [self reportState];
}

- (void)windowDidResize:(NSNotification *)n {
    [self pin];
    [self reportState];
}

- (void)windowDidChangeBackingProperties:(NSNotification *)n {
    [self reportState];
}

- (void)windowDidChangeScreen:(NSNotification *)n {
    [self pin];
    [self reportState];
}

- (void)windowDidChangeOcclusionState:(NSNotification *)n {
    [self reportState];
}

- (void)windowDidMiniaturize:(NSNotification *)n {
    [self reportState];
}

- (void)windowDidDeminiaturize:(NSNotification *)n {
    [self reportState];
}

- (void)windowDidExitFullScreen:(NSNotification *)n {
    [self pin];
    [self reportState];
}

- (void)windowDidEnterFullScreen:(NSNotification *)n {
    [self reportState];
}

@end

static VKHost *VK(void *host) {
    return (__bridge VKHost *)host;
}

void vk_background(void *host, uint8_t appearance) {
    VKHost *state = VK(host);
    state.blur.hidden = appearance != 2;
    state.window.opaque = appearance == 0;
    state.window.backgroundColor =
        state.window.opaque ? NSColor.windowBackgroundColor : NSColor.clearColor;
}

// A plain blur of the desktop, as strong as asked. It is a layer, so it keeps the
// window's rounded corners. The window server's own blur fills them in square.
bool vk_blur(void *host, uint32_t radius) {
    VKHost *state = VK(host);
    Class backdrop = NSClassFromString(@"CABackdropLayer");
    Class filter = NSClassFromString(@"CAFilter");
    if (![backdrop instancesRespondToSelector:@selector(setWindowServerAware:)] ||
        ![filter respondsToSelector:@selector(filterWithType:)])
        return false;
    if (!state.backdrop) {
        NSView *view = [[NSView alloc] initWithFrame:state.surface.frame];
        CALayer *layer = [backdrop layer];
        layer.windowServerAware = YES;
        view.layer = layer;
        view.wantsLayer = YES;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [state.surface.superview addSubview:view positioned:NSWindowBelow relativeTo:state.surface];
        state.backdrop = view;
    }
    state.backdrop.hidden = radius == 0;
    id blur = [filter filterWithType:@"gaussianBlur"];
    [blur setValue:@(radius) forKey:@"inputRadius"];
    [blur setValue:@YES forKey:@"inputNormalizeEdges"];
    state.backdrop.layer.filters = @[ blur ];
    return true;
}

// The window buttons follow what is under them, not the rest of the app.
void vk_light(void *host, bool light) {
    VKHost *state = VK(host);
    state.window.appearance =
        light ? [NSAppearance appearanceNamed:NSAppearanceNameAqua] : nil;
    // AppKit lays its title bar out again for a new appearance, a turn later.
    dispatch_async(dispatch_get_main_queue(), ^{
        if (state.closing) return;
        [state.window layoutIfNeeded];
        [state pin];
    });
}

void *vk_new_window(uint64_t identity, VKRect frame, double minWidth, double minHeight,
                    const char *title, bool custom, bool ownsDrag, uint8_t appearance, VKTrafficLights lights) {
    VKHost *host = VKHost.new;
    NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                              NSWindowStyleMaskResizable | NSWindowStyleMaskMiniaturizable;
    if (custom) style |= NSWindowStyleMaskFullSizeContentView;
    NSRect rect = NSMakeRect(frame.x, frame.y, frame.width, frame.height);
    NSWindow *window = [[NSWindow alloc] initWithContentRect:rect
                                                   styleMask:style
                                                     backing:NSBackingStoreBuffered
                                                       defer:NO];
    window.releasedWhenClosed = NO;
    window.title = [NSString stringWithUTF8String:title];
    window.titleVisibility = custom ? NSWindowTitleHidden : NSWindowTitleVisible;
    window.titlebarAppearsTransparent = custom;
    window.titlebarSeparatorStyle = NSTitlebarSeparatorStyleNone;
    window.minSize = NSMakeSize(minWidth, minHeight);
    window.movableByWindowBackground = !ownsDrag;
    window.tabbingMode = NSWindowTabbingModeDisallowed;
    window.collectionBehavior = NSWindowCollectionBehaviorFullScreenPrimary;
    [window setFrame:rect display:NO];
    NSView *root = [[NSView alloc] initWithFrame:window.contentView.bounds];
    root.wantsLayer = YES;
    host.blur = [[NSVisualEffectView alloc] initWithFrame:root.bounds];
    host.blur.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    host.blur.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    host.blur.material = NSVisualEffectMaterialUnderWindowBackground;
    host.blur.state = NSVisualEffectStateActive;
    [root addSubview:host.blur];
    VKSurface *surface = [[VKSurface alloc] initWithFrame:root.bounds];
    surface.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    surface.identity = identity;
    surface.wantsLayer = YES;
    [surface registerForDraggedTypes:@[ NSPasteboardTypeFileURL ]];
    [root addSubview:surface];
    window.contentView = root;
    [window makeFirstResponder:surface];
    host.window = window;
    host.surface = surface;
    host.lights = lights;
    host.uiScale = 1;
    window.delegate = host;
    [host pin];
    vk_background((__bridge void *)host, appearance);
    return (__bridge_retained void *)host;
}

void vk_destroy(void *host) {
    VKHost *state = (__bridge_transfer VKHost *)host;
    state.closing = YES;
    state.window.delegate = nil;
    [state.link invalidate];
    state.link = nil;
    [state.window close];
}

void *vk_view(void *host) {
    return (__bridge void *)VK(host).surface;
}

void *vk_layer(void *host) {
    return (__bridge void *)VK(host).surface.layer;
}

double vk_scale(void *host) {
    return VK(host).window.backingScaleFactor;
}

bool vk_fullscreen(void *host) {
    return (VK(host).window.styleMask & NSWindowStyleMaskFullScreen) != 0;
}

void vk_show(void *host) {
    NSWindow *window = VK(host).window;
    if (window.isMiniaturized) [window deminiaturize:nil];
    [window makeKeyAndOrderFront:nil];
    [VK(host) reportState];
}

void vk_toggle_fullscreen(void *host) {
    [VK(host).window toggleFullScreen:nil];
}

void vk_zoom(void *host) {
    [VK(host).window performZoom:nil];
}

void vk_minimize(void *host) {
    [VK(host).window miniaturize:nil];
}

void vk_double_click(void *host) {
    NSString *mode = [NSUserDefaults.standardUserDefaults stringForKey:@"AppleActionOnDoubleClick"];
    if ([mode isEqualToString:@"Minimize"])
        vk_minimize(host);
    else if (![mode isEqualToString:@"None"])
        vk_zoom(host);
}

void vk_drag(void *host) {
    NSEvent *event = NSApp.currentEvent;
    if (event.type == NSEventTypeLeftMouseDown) {
        NSWindow *window = VK(host).window;
        dispatch_async(dispatch_get_main_queue(), ^{
            [window performWindowDragWithEvent:event];
        });
    }
}

void vk_ui_scale(void *host, float scale) {
    VK(host).uiScale = scale;
    [VK(host) pin];
}

void vk_order_out(void *host) {
    [VK(host).window orderOut:nil];
}

void vk_focus_content(void *host) {
    [VK(host).window makeFirstResponder:VK(host).surface];
}

// The same action as Edit > Start Dictation. AppKit queries the input client
// synchronously, so wait until the click has returned the editor to Rust.
void vk_start_dictation(void *host) {
    __weak VKSurface *target = VK(host).surface;
    dispatch_async(dispatch_get_main_queue(), ^{
        VKSurface *surface = target;
        if (!surface.window.isKeyWindow || surface.window.firstResponder != surface ||
            surface.selectedRange.location == NSNotFound)
            return;
        [NSApp sendAction:NSSelectorFromString(@"startDictation:") to:nil from:surface];
    });
}

void vk_cursor(void *host, uint8_t kind) {
    NSCursor *cursor;
    switch (kind) {
        case 1:
            cursor = NSCursor.pointingHandCursor;
            break;
        case 2:
            cursor = NSCursor.IBeamCursor;
            break;
        case 3:
            cursor = NSCursor.crosshairCursor;
            break;
        case 4:
            cursor = NSCursor.openHandCursor;
            break;
        case 5:
            cursor = NSCursor.closedHandCursor;
            break;
        case 6:
            cursor = NSCursor.resizeLeftRightCursor;
            break;
        case 7:
            cursor = NSCursor.resizeUpDownCursor;
            break;
        default:
            cursor = NSCursor.arrowCursor;
            break;
    }
    VK(host).surface.pointer = cursor;
    [cursor set];
}

void vk_invalidate(void *host) {
    [VK(host) drawSoon];
}

void vk_animate(void *host) {
    [VK(host) animate];
}
