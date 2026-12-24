#import <AppKit/AppKit.h>
#import <CoreText/CoreText.h>

// A face id indexes a process-lifetime table of distinct typefaces, never a
// borrowed CTFont from a transient line. Size-specific fonts are evictable.
static NSMutableArray<NSFont *> *faces;
static NSMutableDictionary<NSFont *, NSNumber *> *indices;
static NSCache<NSNumber *, NSFont *> *sizes;

static void ensureCatalog(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        faces = [NSMutableArray array];
        indices = [NSMutableDictionary dictionary];
        sizes = [NSCache new];
        sizes.countLimit = 256;
    });
}

static uint32_t remember(NSFont *font) {
    ensureCatalog();
    @synchronized(faces) {
        if (font.pointSize != 14) {
            font = CFBridgingRelease(
                CTFontCreateCopyWithAttributes((__bridge CTFontRef)font, 14, NULL, NULL));
        }
        NSNumber *index = indices[font];
        if (index) return index.unsignedIntValue;
        uint32_t value = (uint32_t)faces.count;
        [faces addObject:font];
        indices[font] = @(value);
        return value;
    }
}

static NSFont *resolve(uint32_t face, float size) {
    union {
        float pt;
        uint32_t bits;
    } k = {.pt = size};

    NSNumber *key = @(((uint64_t)face << 32) | k.bits);
    NSFont *font = [sizes objectForKey:key];
    if (!font) {
        @synchronized(faces) {
            if (face >= faces.count) return [NSFont systemFontOfSize:size];
            font = faces[face];
        }
        if (font.pointSize != size) {
            font = CFBridgingRelease(
                CTFontCreateCopyWithAttributes((__bridge CTFontRef)font, size, NULL, NULL));
        }
        [sizes setObject:font forKey:key];
    }
    return font;
}

uint32_t vk_embedded_font(const uint8_t *bytes, size_t len) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:len freeWhenDone:NO];
        CFArrayRef desc = CTFontManagerCreateFontDescriptorsFromData((__bridge CFDataRef)data);
        if (!desc) return UINT32_MAX;
        CTFontRef face = CFArrayGetCount(desc)
                             ? CTFontCreateWithFontDescriptor(CFArrayGetValueAtIndex(desc, 0), 14, NULL)
                             : NULL;
        CFRelease(desc);
        if (!face) return UINT32_MAX;
        uint32_t index = remember((__bridge NSFont *)face);
        CFRelease(face);
        return index;
    }
}

static NSFontWeight nativeWeight(float weight) {
    if (weight >= 850) return NSFontWeightBlack;
    if (weight >= 750) return NSFontWeightHeavy;
    if (weight >= 650) return NSFontWeightBold;
    if (weight >= 550) return NSFontWeightSemibold;
    if (weight >= 450) return NSFontWeightMedium;
    if (weight >= 350) return NSFontWeightRegular;
    if (weight >= 250) return NSFontWeightLight;
    if (weight >= 150) return NSFontWeightThin;
    return NSFontWeightUltraLight;
}

uint32_t vk_face(const uint8_t *name, size_t len, float weight, bool italic, bool tabular) {
    @autoreleasepool {
        NSString *family = [[NSString alloc] initWithBytes:name
                                                    length:len
                                                  encoding:NSUTF8StringEncoding];
        NSFontWeight w = nativeWeight(weight);
        NSFont *font = nil;
        if (family.length && ![family isEqualToString:@".SystemUIFont"]) {
            NSDictionary *traits = @{
                NSFontWeightTrait : @(w),
                NSFontSymbolicTrait : @(italic ? NSFontDescriptorTraitItalic : 0)
            };
            NSFontDescriptor *descriptor = [NSFontDescriptor fontDescriptorWithFontAttributes:@{
                NSFontFamilyAttribute : family,
                NSFontTraitsAttribute : traits
            }];
            font = [NSFont fontWithDescriptor:descriptor size:14.0];
        }
        if (!font) {
            font = tabular ? [NSFont monospacedDigitSystemFontOfSize:14 weight:w]
                           : [NSFont systemFontOfSize:14 weight:w];
        }
        if (italic && !(font.fontDescriptor.symbolicTraits & NSFontDescriptorTraitItalic)) {
            CTFontRef slanted = CTFontCreateCopyWithSymbolicTraits(
                (__bridge CTFontRef)font, 14, NULL, kCTFontItalicTrait, kCTFontItalicTrait);
            if (slanted) font = CFBridgingRelease(slanted);
        }
        return remember(font);
    }
}

void vk_font_metrics(uint32_t face, float size, float *metrics) {
    @autoreleasepool {
        CTFontRef font = (__bridge CTFontRef)resolve(face, size);
        metrics[0] = CTFontGetAscent(font);
        metrics[1] = CTFontGetDescent(font);
    }
}

typedef struct {
    uint32_t start, length, face;
} VKTextSpan;

typedef void (*VKAddRun)(void *ctx, uint32_t face, bool emoji, size_t count, const CGGlyph *glyphs,
                         const CGPoint *positions, const CFIndex *offsets);

void vk_shape(const uint16_t *chars, size_t length, const VKTextSpan *spans, size_t count, float size,
              float *metrics, void *context, VKAddRun collect) {
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithCharactersNoCopy:(unichar *)chars
                                                             length:length
                                                       freeWhenDone:NO];
        NSMutableAttributedString *styled = [[NSMutableAttributedString alloc] initWithString:text];
        for (size_t i = 0; i < count; i++) {
            VKTextSpan item = spans[i];
            [styled addAttribute:NSFontAttributeName
                           value:resolve(item.face, size)
                           range:NSMakeRange(item.start, item.length)];
        }
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)styled);
        CGFloat up = 0, down = 0;
        metrics[0] = CTLineGetTypographicBounds(line, &up, &down, NULL);
        metrics[1] = up;
        metrics[2] = down;
        CFArrayRef runs = CTLineGetGlyphRuns(line);
        for (CFIndex i = 0; i < CFArrayGetCount(runs); i++) {
            CTRunRef run = (CTRunRef)CFArrayGetValueAtIndex(runs, i);
            CFIndex n = CTRunGetGlyphCount(run);
            if (!n) continue;
            CTFontRef font =
                (CTFontRef)CFDictionaryGetValue(CTRunGetAttributes(run), kCTFontAttributeName);
            bool emoji = (CTFontGetSymbolicTraits(font) & kCTFontTraitColorGlyphs) != 0;
            uint32_t face = remember((__bridge NSFont *)font);
            const CGGlyph *glyphs = CTRunGetGlyphsPtr(run);
            const CGPoint *positions = CTRunGetPositionsPtr(run);
            const CFIndex *offsets = CTRunGetStringIndicesPtr(run);
            CGGlyph *g = NULL;
            CGPoint *p = NULL;
            CFIndex *o = NULL;
            if (!glyphs) {
                g = calloc(n, sizeof(*g));
                CTRunGetGlyphs(run, CFRangeMake(0, n), g);
                glyphs = g;
            }
            if (!positions) {
                p = calloc(n, sizeof(*p));
                CTRunGetPositions(run, CFRangeMake(0, n), p);
                positions = p;
            }
            if (!offsets) {
                o = calloc(n, sizeof(*o));
                CTRunGetStringIndices(run, CFRangeMake(0, n), o);
                offsets = o;
            }
            collect(context, face, emoji, n, glyphs, positions, offsets);
            free(g);
            free(p);
            free(o);
        }
        CFRelease(line);
    }
}

// Baseline-relative pixel bounds, in the UI's top-down coordinate system.
void vk_ink_bounds(uint32_t face, uint16_t glyph, float size, float x, float y, int32_t *out) {
    @autoreleasepool {
        CTFontRef font = (__bridge CTFontRef)resolve(face, size);
        CGRect rect =
            CTFontGetBoundingRectsForGlyphs(font, kCTFontOrientationHorizontal, &glyph, NULL, 1);
        if (CGRectIsEmpty(rect)) {
            memset(out, 0, sizeof(int32_t) * 4);
            return;
        }
        out[0] = floor(CGRectGetMinX(rect) + x) - 1;
        out[1] = floor(-CGRectGetMaxY(rect) + y) - 1;
        out[2] = ceil(CGRectGetMaxX(rect) + x) + 1 - out[0];
        out[3] = ceil(-CGRectGetMinY(rect) + y) + 1 - out[1];
    }
}

bool vk_ink(uint32_t face, uint16_t glyph, float size, float x, float y, size_t width, size_t height,
            bool color, uint8_t *pixels) {
    @autoreleasepool {
        CGColorSpaceRef space = color ? CGColorSpaceCreateWithName(kCGColorSpaceSRGB) : NULL;
        CGContextRef target =
            CGBitmapContextCreate(pixels, width, height, 8, width * (color ? 4 : 1), space,
                                  color ? (kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little)
                                        : (CGBitmapInfo)kCGImageAlphaOnly);
        if (space) CGColorSpaceRelease(space);
        if (!target) return false;
        CTFontRef font = (__bridge CTFontRef)resolve(face, size);
        CGContextSetShouldAntialias(target, true);
        CGContextSetAllowsFontSmoothing(target, true);
        CGContextSetShouldSmoothFonts(target, true);
        CGContextSetShouldSubpixelPositionFonts(target, true);
        CGContextSetShouldSubpixelQuantizeFonts(target, false);
        CGContextSetRGBFillColor(target, 1, 1, 1, 1);
        CGPoint origin = CGPointMake(x, (CGFloat)height - y);
        CTFontDrawGlyphs(font, &glyph, &origin, 1, target);
        CGContextRelease(target);
        return true;
    }
}
