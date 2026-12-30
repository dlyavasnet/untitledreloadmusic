// Draws one emoji with the system's colour emoji font into an RGBA buffer.
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <Foundation/Foundation.h>
#include <string.h>

int ur_render_emoji(const char *utf8, int size, unsigned char *out) {
    @autoreleasepool {
        NSString *text = [NSString stringWithUTF8String:utf8 ? utf8 : ""];
        if (text.length == 0 || size <= 0) return 0;
        memset(out, 0, (size_t)size * (size_t)size * 4);
        CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
        CGContextRef context = CGBitmapContextCreate(
            out, size, size, 8, (size_t)size * 4, space, kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!context) return 0;
        CTFontRef font = CTFontCreateWithName(CFSTR("Apple Color Emoji"), size * 0.78, NULL);
        NSDictionary *attributes = @{(__bridge id)kCTFontAttributeName : (__bridge id)font};
        NSAttributedString *string = [[NSAttributedString alloc] initWithString:text attributes:attributes];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)string);
        CGRect box = CTLineGetImageBounds(line, context);
        CGContextSetTextPosition(
            context,
            (size - box.size.width) / 2 - box.origin.x,
            (size - box.size.height) / 2 - box.origin.y);
        CTLineDraw(line, context);
        CFRelease(line);
        CFRelease(font);
        CGContextRelease(context);
        return 1;
    }
}
