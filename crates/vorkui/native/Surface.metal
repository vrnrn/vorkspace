#include "Paint.h"

struct Vertex {
    float4 position [[position]];
    uint index [[flat]];
};

vertex Vertex surface_vertex(uint vertexId [[vertex_id]], uint instance [[instance_id]],
                             const device VKItem *items [[buffer(0)]],
                             constant float2 &viewport [[buffer(1)]]) {
    float2 corner = float2(vertexId & 1, vertexId >> 1);
    float4 rect = items[instance].rect;
    float2 p = rect.xy + rect.zw * corner;
    if (items[instance].tags.x == 5) {
        p += (corner * 2 - 1) * ceil(items[instance].extra.x * 2 + 1);
    }
    float4 clip = items[instance].clip;
    p = clamp(p, clip.xy, clip.xy + max(clip.zw, float2(0)));
    float2 position = p / viewport * float2(2, -2) + float2(-1, 1);
    return {float4(position, 0, 1), instance};
}

inline float distance_to_box(float2 p, float4 rect, float4 radii) {
    float2 halfSize = max(rect.zw * 0.5, float2(0));
    float2 local = p - rect.xy - halfSize;
    float radius = local.x < 0 ? (local.y < 0 ? radii.x : radii.w) : (local.y < 0 ? radii.y : radii.z);
    radius = min(radius, min(halfSize.x, halfSize.y));
    float2 d = abs(local) - halfSize + radius;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - radius;
}

inline float coverage(float2 p, float4 bounds, float4 radii) {
    return saturate(0.5 - distance_to_box(p, bounds, radii));
}

inline half4 premultiply(float4 color) {
    return half4(float4(color.rgb * color.a, color.a));
}

inline half4 over(half4 src, half4 dest) {
    return src + dest * (1.0h - src.a);
}

inline float ramp(float x, float width) {
    return width > 0 ? saturate(x / width) : 1;
}

inline half4 material(const device VKItem &item, float2 p) {
    float2 local = p - item.rect.xy;
    if (item.tags.y == 0) return premultiply(item.ink);
    float2 axis = item.ramp.xy;
    float span = max(dot(abs(axis), item.rect.zw), 0.0001);
    float t = dot(local - item.rect.zw * 0.5, axis) / span + 0.5;
    float n = saturate((t - item.ramp.z) / max(item.ramp.w - item.ramp.z, 0.0001));
    return premultiply(mix(item.ink, item.end, n));
}

constexpr sampler bilinear(coord::pixel, address::clamp_to_edge, filter::linear);

// A bilinear sample at an integer pixel coordinate averages four input
// pixels. Cover the entire tile before spreading the result over neighbours.
kernel void frost_tiles(texture2d<half> source [[texture(0)]],
                        texture2d<half, access::write> grid [[texture(1)]],
                        constant uint4 &bounds [[buffer(0)]], constant uint &tile [[buffer(1)]],
                        uint2 index [[thread_position_in_grid]]) {
    uint2 top = bounds.xy + index * tile;
    uint2 extent = min(uint2(tile), bounds.zw - index * tile);
    float4 total = 0.0;
    for (uint y = 0; y < extent.y; y += 2) {
        for (uint x = 0; x < extent.x; x += 2) {
            float2 span = float2(min(extent - uint2(x, y), uint2(2)));
            float2 at = float2(top + uint2(x, y)) + span * 0.5;
            total += float4(source.sample(bilinear, at, level(0))) * (span.x * span.y);
        }
    }
    grid.write(half4(total / float(extent.x * extent.y)), index);
}

inline half4 gaussian(texture2d<half> src, float2 point) {
    // Symmetric samples with a normalized, separable Gaussian kernel.
    half4 sum = half4(0);
    for (int j = -2; j <= 2; ++j) {
        half wy = j == 0 ? 0.375h : abs(j) == 1 ? 0.25h : 0.0625h;
        for (int i = -2; i <= 2; ++i) {
            half wx = i == 0 ? 0.375h : abs(i) == 1 ? 0.25h : 0.0625h;
            sum += src.sample(bilinear, point + float2(i, j)) * (wx * wy);
        }
    }
    return sum;
}

// Saved pixels have premultiplied alpha. Interpolate exactly once per group
// so overlapping children and the desktop behind the window are preserved.
inline half4 composite(const device VKItem &item, float2 p, half4 current, texture2d<half> saved) {
    float2 local = p - item.rect.xy;
    float2 at = p - max(floor(item.rect.xy), float2(0));
    half4 before = saved.sample(bilinear, at);
    float alpha = 1;
    switch (item.tags.z) {
        case 20:
            alpha = min(ramp(local.y, item.extra.x), ramp(item.rect.w - local.y, item.extra.y));
            break;
        case 21:
            alpha = ramp(item.rect.z - local.x, item.extra.y);
            break;
        case 22: {
            float d = length(2.0 * local / item.rect.zw - 1.0);
            float t = saturate((d - item.extra.x) / (1.0 - item.extra.x));
            alpha = t * t * t * (t * (6 * t - 15) + 10);
            break;
        }
    }
    return mix(before, current, half(alpha));
}

fragment half4 surface_fragment(Vertex in [[stage_in]], half4 previous [[color(0)]],
                                const device VKItem *items [[buffer(0)]],
                                texture2d<half> bitmap [[texture(0)]],
                                texture2d<half> saved [[texture(1)]]) {
    const device VKItem &item = items[in.index];
    const uint kind = item.tags.x;
    const float2 p = in.position.xy;
    if (item.tags.z >= 20) return composite(item, p, previous, saved);
    half4 src;
    if (kind == 0) {
        float a = coverage(p, item.rect, item.radii);
        half4 fill = material(item, p);
        if (item.tags.z == 1) {
            float2 pos = p - max(floor(item.rect.xy), float2(0));
            fill = over(fill, gaussian(saved, pos / item.extra.x));
            return mix(previous, fill, half(a));
        }
        if (any(item.edges > 0) && item.stroke.a > 0) {
            float4 edges = item.edges;
            float4 inside = float4(item.rect.xy + edges.wx, item.rect.zw - edges.wx - edges.yz);
            float4 cut = max(edges.wyyw, edges.xxzz);
            float core = coverage(p, inside, max(item.radii - cut, float4(0)));
            fill = mix(over(premultiply(item.stroke), fill), fill, half(core));
        }
        src = fill * half(a);
    } else if (kind == 5) {
        float outside = 1.0 - coverage(p, item.inner, item.edges);
        float d = distance_to_box(p, item.rect, item.radii);
        float soft = smoothstep(-1.0, 1.0, -d / max(0.5, item.extra.x));
        src = premultiply(item.ink) * half(soft * outside);
    } else {
        float2 local = p - item.rect.xy;
        if ((kind == 3 || kind == 2) && item.extra.z != 0) {
            float2 center = item.rect.zw * 0.5;
            local -= center;
            local = float2(dot(local, item.extra.xy), dot(local, float2(-item.extra.y, item.extra.x))) +
                    center;
            if (any(local < 0.0) || any(local > item.rect.zw)) return previous;
        }
        float2 uv = local / item.rect.zw * item.uv.zw;
        uv = clamp(uv, float2(0.5), item.uv.zw - 0.5) + item.uv.xy;
        half4 sample = bitmap.sample(bilinear, uv);
        if (kind == 1 || kind == 6)
            src = material(item, p) * sample.r;
        else if (kind == 3)
            src = premultiply(item.ink) * sample.a;
        else if (kind == 4)
            src = sample * half(item.ink.a);
        else {
            src = half4(sample.rgb * sample.a, sample.a) * half(item.ink.a);
        }
        if (kind == 2 || kind == 3) src *= half(coverage(p, item.inner, item.radii));
    }
    return over(src, previous);
}
