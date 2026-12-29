#import "Host.h"

static uint32_t VKModifiers(NSEventModifierFlags flags) {
    return ((flags & NSEventModifierFlagCommand) ? 1 : 0) |
           ((flags & NSEventModifierFlagOption) ? 2 : 0) |
           ((flags & NSEventModifierFlagControl) ? 4 : 0) |
           ((flags & NSEventModifierFlagShift) ? 8 : 0);
}

static NSString *VKKey(NSEvent *event) {
    switch (event.keyCode) {
        case 36:
        case 76:
            return @"enter";
        case 48:
            return @"tab";
        case 49:
            return @"space";
        case 51:
            return @"backspace";
        case 53:
            return @"escape";
        case 115:
            return @"home";
        case 116:
            return @"pageup";
        case 117:
            return @"delete";
        case 119:
            return @"end";
        case 121:
            return @"pagedown";
        case 123:
            return @"left";
        case 124:
            return @"right";
        case 125:
            return @"down";
        case 126:
            return @"up";
    }
    NSString *name = [event charactersByApplyingModifiers:0];
    if (name.length == 1) {
        unichar key = [name characterAtIndex:0];
        if (key >= NSF1FunctionKey && key <= NSF35FunctionKey)
            return [NSString stringWithFormat:@"f%d", key - NSF1FunctionKey + 1];
    }
    return (name.length ? name : event.charactersIgnoringModifiers).lowercaseString;
}

static void VKCopyString(void *context, const uint8_t *bytes, size_t length) {
    NSMutableData *result = (__bridge NSMutableData *)context;
    [result appendBytes:bytes length:length];
}

static NSString *VKPlain(id value) {
    if ([value isKindOfClass:NSAttributedString.class]) return [value string];
    return value;
}

@implementation VKSurface

- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstResponder {
    return YES;
}

- (BOOL)acceptsFirstMouse:(NSEvent *)event {
    return YES;
}

- (BOOL)isOpaque {
    return NO;
}

// AppKit moves the window from any non-opaque view under the titlebar. When
// the app owns that drag, a press on a tab must reach the tab instead.
- (BOOL)mouseDownCanMoveWindow {
    return self.window.movableByWindowBackground;
}

- (CALayer *)makeBackingLayer {
    CAMetalLayer *layer = CAMetalLayer.layer;
    layer.opaque = NO;
    layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
    // Metal also reads the drawable when compositing a frosted surface.
    layer.framebufferOnly = NO;
    layer.presentsWithTransaction = NO;
    layer.maximumDrawableCount = 3;
    layer.allowsNextDrawableTimeout = YES;
    return layer;
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    // AppKit follows visibleRect for us, including after resizes.
    if (self.tracker) return;
    self.tracker =
        [[NSTrackingArea alloc] initWithRect:NSZeroRect
                                     options:NSTrackingInVisibleRect | NSTrackingActiveInKeyWindow |
                                             NSTrackingMouseMoved | NSTrackingMouseEnteredAndExited |
                                             NSTrackingCursorUpdate | NSTrackingEnabledDuringMouseDrag
                                       owner:self
                                    userInfo:nil];
    [self addTrackingArea:self.tracker];
}

- (void)cursorUpdate:(NSEvent *)event {
    [(self.pointer ?: NSCursor.arrowCursor) set];
}

- (void)mouse:(NSEvent *)event kind:(uint32_t)kind {
    NSPoint position = [self convertPoint:event.locationInWindow fromView:nil];
    VKEvent input = {
        .kind = kind, .x = position.x, .y = position.y, .modifiers = VKModifiers(event.modifierFlags)};
    switch (kind) {
        case 1:
        case 2:
            input.button = (uint32_t)event.buttonNumber;
            input.count = (uint32_t)event.clickCount;
            if (kind == 1 && self.window.firstResponder != self) [self.window makeFirstResponder:self];
            break;
        case 3:
            input.button = UINT32_MAX;
            if (event.type == NSEventTypeLeftMouseDragged ||
                event.type == NSEventTypeRightMouseDragged ||
                event.type == NSEventTypeOtherMouseDragged)
                input.button = (uint32_t)event.buttonNumber;
            break;
        case 4:
            input.dx = event.scrollingDeltaX;
            input.dy = event.scrollingDeltaY;
            input.flags = event.hasPreciseScrollingDeltas;
            break;
        case 5:
            input.dx = event.magnification;
            break;
    }
    vk_event(self.identity, &input);
}

- (void)mouseDown:(NSEvent *)event {
    [self mouse:event kind:1];
}

- (void)rightMouseDown:(NSEvent *)event {
    [self mouse:event kind:1];
}

- (void)otherMouseDown:(NSEvent *)event {
    [self mouse:event kind:1];
}

- (void)mouseUp:(NSEvent *)event {
    [self mouse:event kind:2];
}

- (void)rightMouseUp:(NSEvent *)event {
    [self mouse:event kind:2];
}

- (void)otherMouseUp:(NSEvent *)event {
    [self mouse:event kind:2];
}

- (void)mouseMoved:(NSEvent *)event {
    [self mouse:event kind:3];
}

- (void)mouseEntered:(NSEvent *)event {
    [self mouse:event kind:3];
}

- (void)mouseExited:(NSEvent *)event {
    [self mouse:event kind:6];
}

- (void)mouseDragged:(NSEvent *)event {
    [self mouse:event kind:3];
}

- (void)rightMouseDragged:(NSEvent *)event {
    [self mouse:event kind:3];
}

- (void)otherMouseDragged:(NSEvent *)event {
    [self mouse:event kind:3];
}

- (void)scrollWheel:(NSEvent *)event {
    [self mouse:event kind:4];
}

- (void)magnifyWithEvent:(NSEvent *)event {
    [self mouse:event kind:5];
}

- (BOOL)routeKey:(NSEvent *)event down:(BOOL)down {
    NSString *key = VKKey(event);
    VKEvent input = {.kind = down ? 7 : 8,
                     .key = key.UTF8String,
                     .characters = event.characters.UTF8String,
                     .flags = event.isARepeat,
                     .modifiers = VKModifiers(event.modifierFlags)};
    return vk_event(self.identity, &input);
}

- (BOOL)performKeyEquivalent:(NSEvent *)event {
    if (self.window.firstResponder == self && (event.modifierFlags & NSEventModifierFlagCommand))
        return [self routeKey:event down:YES];
    return [super performKeyEquivalent:event];
}

- (void)keyDown:(NSEvent *)event {
    if (self.hasMarkedText) {
        [self interpretKeyEvents:@[ event ]];
    } else if (![self routeKey:event down:YES]) {
        [self interpretKeyEvents:@[ event ]];
    }
}

- (void)keyUp:(NSEvent *)event {
    [self routeKey:event down:NO];
}

- (void)doCommandBySelector:(SEL)selector {
    if (selector == @selector(cancelOperation:) && self.hasMarkedText) {
        [self.inputContext discardMarkedText];
        [self unmarkText];
    }
}

- (NSRange)selectedRange {
    VKEdit edit = {};
    return vk_edit(self.identity, 1, &edit) ? NSMakeRange(edit.start, edit.length)
                                            : NSMakeRange(NSNotFound, 0);
}

- (NSRange)markedRange {
    VKEdit edit = {};
    return vk_edit(self.identity, 2, &edit) ? NSMakeRange(edit.start, edit.length)
                                            : NSMakeRange(NSNotFound, 0);
}

- (BOOL)hasMarkedText {
    return self.markedRange.location != NSNotFound;
}

- (void)unmarkText {
    VKEdit edit = {};
    vk_edit(self.identity, 3, &edit);
}

- (NSArray<NSAttributedStringKey> *)validAttributesForMarkedText {
    return @[];
}

- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)range
                                                actualRange:(NSRangePointer)actual {
    NSMutableData *data = NSMutableData.data;
    VKEdit edit = {.start = range.location,
                   .length = range.length,
                   .respond = VKCopyString,
                   .context = (__bridge void *)data};
    if (!vk_edit(self.identity, 4, &edit)) return nil;
    if (actual) *actual = NSMakeRange(edit.start, edit.length);
    NSString *s = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return s ? [[NSAttributedString alloc] initWithString:s] : nil;
}

- (NSRect)firstRectForCharacterRange:(NSRange)range actualRange:(NSRangePointer)actual {
    VKEdit edit = {.start = range.location, .length = range.length};
    if (!vk_edit(self.identity, 5, &edit)) return NSZeroRect;
    if (actual) *actual = range;
    VKRect r = edit.bounds;
    NSRect local = NSMakeRect(r.x, r.y, r.width, r.height);
    return [self.window convertRectToScreen:[self convertRect:local toView:nil]];
}

// AppKit uses screen coordinates to place its dictation indicator by the caret.
- (NSRect)unionRectInVisibleSelectedRange {
    NSRange range = self.selectedRange;
    if (range.location == NSNotFound) return NSZeroRect;
    return [self firstRectForCharacterRange:range actualRange:NULL];
}

- (NSRect)documentVisibleRect {
    return [self.window convertRectToScreen:[self convertRect:self.visibleRect toView:nil]];
}

- (NSUInteger)characterIndexForPoint:(NSPoint)position {
    NSPoint local = [self convertPoint:[self.window convertPointFromScreen:position] fromView:nil];
    VKEdit edit = {.bounds = {local.x, local.y, 0, 0}};
    return vk_edit(self.identity, 6, &edit) ? edit.start : NSNotFound;
}

- (void)insertText:(id)value replacementRange:(NSRange)range {
    NSData *data = [VKPlain(value) dataUsingEncoding:NSUTF8StringEncoding];
    VKEdit edit = {
        .start = range.location, .length = range.length, .bytes = data.bytes, .count = data.length};
    vk_edit(self.identity, 7, &edit);
}

- (void)setMarkedText:(id)value selectedRange:(NSRange)selection replacementRange:(NSRange)range {
    NSData *data = [VKPlain(value) dataUsingEncoding:NSUTF8StringEncoding];
    VKEdit edit = {.start = range.location,
                   .length = range.length,
                   .selection = selection.location,
                   .selectedLength = selection.length,
                   .bytes = data.bytes,
                   .count = data.length};
    vk_edit(self.identity, 8, &edit);
}

- (NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    NSArray *files = [sender.draggingPasteboard
        readObjectsForClasses:@[ NSURL.class ]
                      options:@{NSPasteboardURLReadingFileURLsOnlyKey : @YES}];
    if (!files.count) return NSDragOperationNone;
    NSData *json = [NSJSONSerialization dataWithJSONObject:[files valueForKey:@"path"]
                                                   options:0
                                                     error:nil];
    if (!json) return NSDragOperationNone;
    vk_drop_files(self.identity, json.bytes, json.length);
    return [self draggingUpdated:sender];
}

- (NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)sender {
    NSPoint p = [self convertPoint:sender.draggingLocation fromView:nil];
    VKEvent event = {.kind = 3, .x = p.x, .y = p.y, .button = 0};
    vk_event(self.identity, &event);
    return NSDragOperationCopy;
}

- (void)draggingExited:(id<NSDraggingInfo>)sender {
    VKEvent event = {.kind = 9};
    vk_event(self.identity, &event);
}

- (BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    NSPoint p = [self convertPoint:sender.draggingLocation fromView:nil];
    VKEvent event = {.kind = 2, .x = p.x, .y = p.y, .button = 0, .count = 1};
    vk_event(self.identity, &event);
    return YES;
}

@end
