#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#include <stdint.h>
#include <stdbool.h>

typedef struct {
    double x, y, width, height;
} VKRect;

typedef struct {
    double x, y, dx, dy;
    uint32_t kind, modifiers, button, count, flags;
    const char *key;
    const char *characters;
} VKEvent;

typedef struct {
    size_t start, length, selection, selectedLength;
    VKRect bounds;
    const uint8_t *bytes;
    size_t count;
    void *context;
    void (*respond)(void *, const uint8_t *, size_t);
} VKEdit;

void vk_launch(void);
void vk_reopen(void);
void vk_terminate(void);
void vk_command(size_t index);
void vk_frame(uint64_t id);
void vk_frame_complete(uint64_t id, bool success);
void vk_state(uint64_t id, double width, double height, double scale, bool active, bool visible);
void vk_request_close(uint64_t id);
bool vk_event(uint64_t id, const VKEvent *event);
bool vk_edit(uint64_t id, uint32_t kind, VKEdit *edit);
void vk_drop_files(uint64_t id, const uint8_t *json, size_t size);

@interface VKSurface : NSView <NSTextInputClient, NSDraggingDestination>
@property(nonatomic) uint64_t identity;
- (BOOL)routeKey:(NSEvent *)event down:(BOOL)down;
@property(nonatomic, strong) NSCursor *pointer;
@property(nonatomic, strong) NSTrackingArea *tracker;
@end
