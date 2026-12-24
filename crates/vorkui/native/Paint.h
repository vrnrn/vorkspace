#ifdef __METAL_VERSION__
#include <metal_stdlib>
using namespace metal;
#else
#include <simd/simd.h>
typedef simd_float4 float4;
typedef simd_uint4 uint4;
#endif

// One fixed layout across C, Metal and Rust. All coordinates are device pixels.
typedef struct VKItem {
    float4 rect;
    float4 clip;
    float4 radii;
    float4 edges;
    float4 ink;
    float4 end;
    float4 stroke;
    float4 ramp;
    float4 uv;
    float4 inner;
    float4 extra;
    uint4 tags;
} VKItem;
