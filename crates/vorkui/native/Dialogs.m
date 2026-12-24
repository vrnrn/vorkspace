#import <AppKit/AppKit.h>

static id VKParse(const char *json) {
    NSData *data = [NSData dataWithBytes:json length:strlen(json)];
    return [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
}

void vk_read_clipboard(void *context, void (*add)(void *, uint32_t, const uint8_t *, size_t)) {
    NSPasteboard *board = NSPasteboard.generalPasteboard;
    NSArray<NSURL *> *files = [board readObjectsForClasses:@[ NSURL.class ]
                                                   options:@{
                                                       NSPasteboardURLReadingFileURLsOnlyKey : @YES
                                                   }];
    if (files.count) {
        NSData *json = [NSJSONSerialization dataWithJSONObject:[files valueForKey:@"path"]
                                                       options:0
                                                         error:nil];
        if (json) add(context, 2, json.bytes, json.length);
    }
    NSData *text =
        [[board stringForType:NSPasteboardTypeString] dataUsingEncoding:NSUTF8StringEncoding];
    if (text) add(context, 1, text.bytes, text.length);
    if (files.count) return;
    for (NSPasteboardItem *item in board.pasteboardItems) {
        NSData *data = [item dataForType:NSPasteboardTypePNG];
        if (!data) {
            NSData *tiff = [item dataForType:NSPasteboardTypeTIFF];
            if (tiff) {
                NSBitmapImageRep *bitmap = [NSBitmapImageRep imageRepWithData:tiff];
                data = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
            }
        }
        if (data) add(context, 3, data.bytes, data.length);
    }
}

void vk_write_clipboard(uint32_t kind, const uint8_t *bytes, size_t length) {
    NSPasteboard *board = NSPasteboard.generalPasteboard;
    NSData *data = [NSData dataWithBytes:bytes length:length];
    if (kind == 1) {
        NSString *text = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        if (!text) return;
        [board clearContents];
        [board setString:text forType:NSPasteboardTypeString];
    } else if (kind == 2) {
        NSMutableArray *files = [NSMutableArray array];
        for (NSString *path in [NSJSONSerialization JSONObjectWithData:data options:0 error:nil]) {
            [files addObject:[NSURL fileURLWithPath:path]];
        }
        if (files.count) {
            [board clearContents];
            [board writeObjects:files];
        }
    } else {
        NSImage *image = [[NSImage alloc] initWithData:data];
        if (image) {
            [board clearContents];
            [board writeObjects:@[ image ]];
        }
    }
}

void vk_open_panel(const char *options, void *context, void (*finish)(void *, const char *)) {
    NSDictionary *settings = VKParse(options);
    dispatch_async(dispatch_get_main_queue(), ^{
        NSOpenPanel *panel = NSOpenPanel.openPanel;
        panel.canChooseFiles = [settings[@"files"] boolValue];
        panel.canChooseDirectories = [settings[@"directories"] boolValue];
        panel.allowsMultipleSelection = [settings[@"multiple"] boolValue];
        if (settings[@"prompt"] != NSNull.null) panel.prompt = settings[@"prompt"];
        [panel beginWithCompletionHandler:^(NSModalResponse result) {
            if (result != NSModalResponseOK) {
                finish(context, NULL);
                return;
            }
            NSData *data = [NSJSONSerialization dataWithJSONObject:[panel.URLs valueForKey:@"path"]
                                                           options:0
                                                             error:nil];
            NSString *json = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
            finish(context, json.UTF8String);
        }];
    });
}

void vk_alert(void *view, const char *details, void *context, void (*finish)(void *, size_t)) {
    NSDictionary *options = VKParse(details);
    NSWindow *window = ((__bridge NSView *)view).window;
    dispatch_async(dispatch_get_main_queue(), ^{
        NSAlert *panel = NSAlert.new;
        panel.alertStyle =
            [options[@"critical"] boolValue] ? NSAlertStyleCritical : NSAlertStyleWarning;
        panel.messageText = options[@"title"];
        if (options[@"detail"] != NSNull.null) panel.informativeText = options[@"detail"];
        for (NSString *label in options[@"buttons"]) {
            NSButton *button = [panel addButtonWithTitle:label];
            if ([label isEqualToString:@"Cancel"]) button.keyEquivalent = @"\e";
            if ([label isEqualToString:@"Delete"] || [label isEqualToString:@"Discard"])
                button.hasDestructiveAction = YES;
        }
        [panel beginSheetModalForWindow:window
                      completionHandler:^(NSModalResponse status) {
                          finish(context, (size_t)(status - NSAlertFirstButtonReturn));
                      }];
    });
}
