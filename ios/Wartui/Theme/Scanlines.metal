#include <metal_stdlib>
using namespace metal;

/// Darkens a line `thickness` points high every `spacing` points down the layer.
///
/// SwiftUI passes `position` in the layer's points and `color` premultiplied. Scaling the color
/// alone mixes black in and leaves the layer's own transparency as it is.
[[ stitchable ]] half4 scanlines(
    float2 position, half4 color, float spacing, float thickness, float strength) {
  bool onLine = fmod(position.y, spacing) < thickness;
  return onLine ? half4(color.rgb * half(1 - strength), color.a) : color;
}
