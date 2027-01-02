#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#include "Host.h"
#include "Paint.h"

typedef struct VKBatch {
    void *texture;
    uint32_t first;
    uint32_t count;
} VKBatch;

_Static_assert(sizeof(VKItem) == 192, "Unexpected shader record stride");

@interface VKRenderer : NSObject
@property(nonatomic, strong) id<MTLDevice> device;
@property(nonatomic, strong) id<MTLCommandQueue> queue;
@property(nonatomic, strong) id<MTLRenderPipelineState> pipeline;
@property(nonatomic, strong) id<MTLComputePipelineState> frost;
@property(nonatomic, strong) id<MTLTexture> fallback;
@property(nonatomic, strong) CAMetalLayer *layer;
@property(nonatomic) uint64_t window;
- (void)trackFrame:(id<MTLCommandBuffer>)commands;
@end

@implementation VKRenderer {
    CFTimeInterval _idleAt;
    BOOL _rendering;
}

// Core Animation can keep the front image on screen without the spare
// drawables. Keep the queue, pipelines and atlas warm for the next input.
- (void)trimAfter:(CFTimeInterval)delay {
    __weak VKRenderer *owner = self;
    dispatch_time_t when = dispatch_time(DISPATCH_TIME_NOW, (int64_t)(delay * NSEC_PER_SEC));
    dispatch_after(when, dispatch_get_main_queue(), ^{
        VKRenderer *renderer = owner;
        if (!renderer) return;
        // Completion will start the idle timer again. Never detach a layer
        // while the GPU is still writing its next image.
        if (renderer->_rendering) {
            renderer->_idleAt = 0;
            return;
        }
        CFTimeInterval remaining = renderer->_idleAt - CACurrentMediaTime();
        if (remaining > 0) {
            [renderer trimAfter:remaining];
        } else {
            renderer.layer.device = nil;
            renderer->_idleAt = 0;
        }
    });
}

- (void)didFinish {
    // Staggered minute labels can be several seconds apart. A long grace
    // period would keep the window's spare drawables alive indefinitely.
    const CFTimeInterval idle = 1;
    if (!_idleAt) [self trimAfter:idle];
    _idleAt = CACurrentMediaTime() + idle;
}

- (void)trackFrame:(id<MTLCommandBuffer>)commands {
    _rendering = YES;
    __weak VKRenderer *owner = self;
    [commands addCompletedHandler:^(id<MTLCommandBuffer> completed) {
        bool success = completed.status == MTLCommandBufferStatusCompleted;
        if (!success) NSLog(@"VorkUI Metal error: %@", completed.error);
        dispatch_async(dispatch_get_main_queue(), ^{
            VKRenderer *renderer = owner;
            if (!renderer) return;
            renderer->_rendering = NO;
            [renderer didFinish];
            vk_frame_complete(renderer.window, success);
        });
    }];
}

@end

static VKRenderer *VKDevice(void *device) {
    return (__bridge VKRenderer *)device;
}

static id<MTLTexture> VKTexture(VKRenderer *r, NSUInteger width, NSUInteger height,
                                MTLPixelFormat format, MTLTextureUsage usage, MTLStorageMode storage) {
    MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format
                                                                                 width:width
                                                                                height:height
                                                                             mipmapped:NO];
    d.storageMode = storage;
    d.usage = usage;
    return [r.device newTextureWithDescriptor:d];
}

void *vk_renderer(const void *library, size_t length, void *layer, uint64_t window) {
    @autoreleasepool {
        VKRenderer *r = VKRenderer.new;
        r.device = MTLCreateSystemDefaultDevice();
        if (!r.device) return NULL;
        r.queue = [r.device newCommandQueue];
        // The embedded library is static data in the application executable.
        dispatch_data_t data = dispatch_data_create(library, length, NULL,
                                                    ^{
                                                    });
        NSError *error = nil;
        id<MTLLibrary> shaders = [r.device newLibraryWithData:data error:&error];
        if (!shaders) {
            NSLog(@"VorkUI Metal library: %@", error);
            return NULL;
        }
        MTLRenderPipelineDescriptor *d = MTLRenderPipelineDescriptor.new;
        d.label = @"Vorkspace surface";
        d.vertexFunction = [shaders newFunctionWithName:@"surface_vertex"];
        d.fragmentFunction = [shaders newFunctionWithName:@"surface_fragment"];
        d.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
        r.pipeline = [r.device newRenderPipelineStateWithDescriptor:d error:&error];
        if (!r.pipeline) {
            NSLog(@"VorkUI Metal pipeline: %@", error);
            return NULL;
        }
        r.frost =
            [r.device newComputePipelineStateWithFunction:[shaders newFunctionWithName:@"frost_tiles"]
                                                    error:&error];
        if (!r.frost) {
            NSLog(@"VorkUI Metal frost: %@", error);
            return NULL;
        }
        r.fallback =
            VKTexture(r, 1, 1, MTLPixelFormatR8Unorm, MTLTextureUsageShaderRead, MTLStorageModeShared);
        r.layer = (__bridge CAMetalLayer *)layer;
        r.window = window;
        return (__bridge_retained void *)r;
    }
}

void vk_release_object(void *ptr) {
    CFRelease(ptr);
}

void *vk_texture(void *renderer, uint32_t width, uint32_t height, bool color) {
    id<MTLTexture> tex = VKTexture(VKDevice(renderer), width, height,
                                   color ? MTLPixelFormatBGRA8Unorm : MTLPixelFormatR8Unorm,
                                   MTLTextureUsageShaderRead, MTLStorageModeShared);
    return (__bridge_retained void *)tex;
}

void vk_upload(void *texture, uint32_t x, uint32_t y, uint32_t width, uint32_t height,
               const uint8_t *bytes, size_t stride) {
    id<MTLTexture> tex = (__bridge id<MTLTexture>)texture;
    [tex replaceRegion:MTLRegionMake2D(x, y, width, height)
           mipmapLevel:0
             withBytes:bytes
           bytesPerRow:stride];
}

static vector_uint4 VKPixelBounds(id<MTLTexture> screen, float4 rect) {
    int x = MAX(0, (int)floorf(rect.x));
    int y = MAX(0, (int)floorf(rect.y));
    int right = MIN((int)screen.width, (int)ceilf(rect.x + rect.z));
    int bottom = MIN((int)screen.height, (int)ceilf(rect.y + rect.w));
    return (vector_uint4){x, y, MAX(0, right - x), MAX(0, bottom - y)};
}

static id<MTLTexture> VKSave(VKRenderer *r, id<MTLCommandBuffer> commands, id<MTLTexture> screen,
                             float4 rect) {
    vector_uint4 bounds = VKPixelBounds(screen, rect);
    if (!bounds.z || !bounds.w) return nil;
    id<MTLTexture> copy = VKTexture(r, bounds.z, bounds.w, screen.pixelFormat,
                                    MTLTextureUsageShaderRead, MTLStorageModePrivate);
    if (!copy) return nil;
    id<MTLBlitCommandEncoder> blit = commands.blitCommandEncoder;
    [blit copyFromTexture:screen
              sourceSlice:0
              sourceLevel:0
             sourceOrigin:MTLOriginMake(bounds.x, bounds.y, 0)
               sourceSize:MTLSizeMake(bounds.z, bounds.w, 1)
                toTexture:copy
         destinationSlice:0
         destinationLevel:0
        destinationOrigin:MTLOriginMake(0, 0, 0)];
    [blit endEncoding];
    return copy;
}

// Expose a small, area-filtered copy for broad blurs. The GPU reads the
// drawable directly. Grouped effects keep exact pixels.
static id<MTLTexture> VKFrost(VKRenderer *r, id<MTLCommandBuffer> commands, id<MTLTexture> screen,
                              const VKItem *item) {
    vector_uint4 bounds = VKPixelBounds(screen, item->rect);
    uint32_t tile = (uint32_t)item->extra.x;
    if (!bounds.z || !bounds.w || !tile) return nil;
    id<MTLTexture> grid =
        VKTexture(r, (bounds.z + tile - 1) / tile, (bounds.w + tile - 1) / tile, screen.pixelFormat,
                  MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite, MTLStorageModePrivate);
    if (!grid) return nil;
    id<MTLComputeCommandEncoder> filter = commands.computeCommandEncoder;
    [filter setComputePipelineState:r.frost];
    [filter setTexture:screen atIndex:0];
    [filter setTexture:grid atIndex:1];
    [filter setBytes:&bounds length:sizeof(bounds) atIndex:0];
    [filter setBytes:&tile length:sizeof(tile) atIndex:1];
    [filter dispatchThreads:MTLSizeMake(grid.width, grid.height, 1)
        threadsPerThreadgroup:MTLSizeMake(8, 8, 1)];
    [filter endEncoding];
    return grid;
}

static id<MTLRenderCommandEncoder> VKPass(VKRenderer *r, id<MTLCommandBuffer> commands,
                                          id<MTLTexture> screen, id<MTLBuffer> records, bool clear) {
    MTLRenderPassDescriptor *pass = MTLRenderPassDescriptor.renderPassDescriptor;
    pass.colorAttachments[0].texture = screen;
    pass.colorAttachments[0].loadAction = clear ? MTLLoadActionClear : MTLLoadActionLoad;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLRenderCommandEncoder> encoder = [commands renderCommandEncoderWithDescriptor:pass];
    [encoder setRenderPipelineState:r.pipeline];
    vector_float2 viewport = {(float)screen.width, (float)screen.height};
    [encoder setVertexBuffer:records offset:0 atIndex:0];
    [encoder setVertexBytes:&viewport length:sizeof(viewport) atIndex:1];
    [encoder setFragmentBuffer:records offset:0 atIndex:0];
    [encoder setFragmentTexture:r.fallback atIndex:1];
    return encoder;
}

// A nil output pointer presents asynchronously. Only a requested capture
// waits for the command buffer and reads the pixels back to the CPU.
bool vk_render(void *renderer, uint32_t width, uint32_t height, const VKItem *items, size_t count,
               const VKBatch *batches, size_t batchCount, uint8_t *output) {
    @autoreleasepool {
        VKRenderer *r = VKDevice(renderer);
        id<CAMetalDrawable> frame = nil;
        id<MTLTexture> screen;
        if (output) {
            screen = VKTexture(r, width, height, MTLPixelFormatBGRA8Unorm,
                               MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead,
                               MTLStorageModeShared);
        } else {
            if (!r.layer.device) r.layer.device = r.device;
            CGSize size = CGSizeMake(width, height);
            if (!CGSizeEqualToSize(r.layer.drawableSize, size)) r.layer.drawableSize = size;
            frame = [r.layer nextDrawable];
            screen = frame.texture;
        }
        if (!screen) return false;
        id<MTLCommandBuffer> commands = r.queue.commandBuffer;
        id<MTLBuffer> records = count ? [r.device newBufferWithBytes:items
                                                              length:sizeof(VKItem) * count
                                                             options:MTLResourceStorageModeShared]
                                      : [r.device newBufferWithLength:sizeof(VKItem)
                                                              options:MTLResourceStorageModeShared];
        if (!records || !commands) return false;
        id<MTLRenderCommandEncoder> encoder = VKPass(r, commands, screen, records, true);
        NSMutableArray<id<MTLTexture>> *backdrops = nil;
        for (size_t i = 0; i < batchCount; ++i) {
            const VKBatch b = batches[i];
            const VKItem item = items[b.first];
            uint32_t effect = item.tags.z;
            id<MTLTexture> saved = nil;
            if (effect == 1 || (effect >= 10 && effect < 20)) {
                [encoder endEncoding];
                encoder = nil;
                saved = effect == 1 ? VKFrost(r, commands, screen, &item)
                                    : VKSave(r, commands, screen, item.rect);
                if (effect >= 10) {
                    if (!backdrops) backdrops = NSMutableArray.array;
                    [backdrops addObject:saved ?: r.fallback];
                    continue;
                }
            } else if (effect >= 20) {
                if (!backdrops.count) continue;
                saved = backdrops.lastObject;
                [backdrops removeLastObject];
                if (saved == r.fallback) continue;
            }
            if (!encoder) encoder = VKPass(r, commands, screen, records, false);
            [encoder setFragmentTexture:b.texture ? (__bridge id<MTLTexture>)b.texture : r.fallback
                                atIndex:0];
            if (saved) [encoder setFragmentTexture:saved atIndex:1];
            [encoder drawPrimitives:MTLPrimitiveTypeTriangleStrip
                        vertexStart:0
                        vertexCount:4
                      instanceCount:b.count
                       baseInstance:b.first];
        }
        [encoder endEncoding];
        if (frame) {
            [r trackFrame:commands];
            [commands presentDrawable:frame];
        }
        [commands commit];
        if (output) {
            [commands waitUntilCompleted];
            if (commands.status != MTLCommandBufferStatusCompleted) {
                NSLog(@"VorkUI Metal error: %@", commands.error);
                return false;
            }
            [screen getBytes:output
                 bytesPerRow:width * 4
                  fromRegion:MTLRegionMake2D(0, 0, width, height)
                 mipmapLevel:0];
        }
        return true;
    }
}
