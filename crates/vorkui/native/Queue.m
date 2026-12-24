#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>

typedef void (*VKInvocation)(void *);

void vk_post(bool main, void *data, VKInvocation run) {
    dispatch_queue_t queue =
        main ? dispatch_get_main_queue() : dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0);
    dispatch_async(queue, ^{
        @autoreleasepool {
            run(data);
        }
    });
}

// An alarm has two owners. Dispatch keeps the Rust payload through the
// cancellation handler. The awaiting future owns the dispatch source.
void *vk_delay(uint64_t nanos, void *data, VKInvocation run, VKInvocation release) {
    dispatch_source_t source = dispatch_source_create(
        DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0));
    dispatch_source_set_event_handler(source, ^{
        run(data);
    });
    dispatch_source_set_cancel_handler(source, ^{
        release(data);
    });
    dispatch_source_set_timer(source, dispatch_time(DISPATCH_TIME_NOW, nanos), DISPATCH_TIME_FOREVER,
                              MIN(nanos / 20, 25000000));
    dispatch_activate(source);
    return (__bridge_retained void *)source;
}

void vk_cancel(void *token) {
    dispatch_source_t source = (__bridge_transfer dispatch_source_t)token;
    dispatch_source_cancel(source);
}
