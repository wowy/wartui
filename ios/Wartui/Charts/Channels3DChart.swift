import Charts
import Spatial
import SwiftUI

/// The channel bars in the 3D style: a box for each channel and a row for each run of them, the
/// first in front.
///
/// The pose is fixed. The chart takes it as a value and not a binding, so a drag over it scrolls
/// the screen rather than turning the chart.
struct Channels3DChart: View {
  let bands: [ChannelBand]

  var body: some View {
    HStack(spacing: 8) {
      GeometryReader { chart in
        boxes(in: ChannelsScene(bands: bands, size: chart.size))
      }
      names
    }
  }

  private func boxes(in scene: ChannelsScene) -> some View {
    Chart3D(scene.boxes) { box in
      ChannelBox(box: box)
    }
    // From above and turned a little. Lower, the front row's tall boxes hide the back rows,
    // and square on, no side shows.
    .chart3DPose(Chart3DPose(azimuth: .degrees(-12), inclination: .degrees(30)))
    // Perspective splays the boxes at the edges and shrinks the back rows, so equal counts would
    // not look equal.
    .chart3DCameraProjection(.orthographic)
    .chartXScale(domain: scene.width, range: scene.width.points)
    .chartYScale(domain: scene.height, range: scene.height.points)
    .chartZScale(domain: scene.depth, range: scene.depth.points)
    .chartXAxis(.hidden)
    .chartYAxis(.hidden)
    .chartZAxis(.hidden)
  }

  /// The runs' names beside the rows' ends, the back row's at the top as it is drawn. They stand
  /// outside the chart because a `Chart3D` draws its axis labels in black, whatever style they
  /// are given.
  private var names: some View {
    VStack(alignment: .leading, spacing: 10) {
      ForEach(bands.reversed()) { band in
        if let name = band.runName { Text(verbatim: name) }
      }
    }
    .themeFont(.label)
    // The names share the chart's height and width, so past this size they would crowd it out.
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .foregroundStyle(.textSecondary)
    .fixedSize()
  }
}

/// Where each channel's box stands, in the units a `Chart3D` draws in: two to the chart's height,
/// with zero at the middle.
///
/// The chart's scales map these units to themselves. Swift Charts scales a rectangle's extent as
/// if it were a position, so only a scale that keeps zero at zero draws one its right size.
nonisolated struct ChannelsScene: Equatable, Sendable {
  struct Box: Identifiable, Equatable, Sendable {
    let id: Int
    let x: Range<Double>
    let y: Range<Double>
    let z: Range<Double>
  }

  let width: ClosedRange<Double>
  let height: ClosedRange<Double> = -0.42...0.42
  let depth: ClosedRange<Double> = -0.8...0.8
  let boxes: [Box]

  init(bands: [ChannelBand], size: CGSize) {
    // As wide as the chart has room for, less the lean of the pose. Past the cap the lean would
    // take the corners over the top and the bottom.
    let half = min(max(0.5, Double(size.width / max(size.height, 1)) - 0.2), 2.2)
    let slot = 2 * half / Double(max(bands.map(\.bars.count).max() ?? 0, 1))
    let row = (depth.upperBound - depth.lowerBound) / Double(max(bands.count, 1))
    let highest = Double(max(bands.flatMap(\.bars).map(\.sightings).max() ?? 0, 1))

    var boxes: [Box] = []
    for band in bands {
      // The nearest to the viewer is the greatest.
      let middle = depth.upperBound - (Double(band.id) + 0.5) * row
      for (place, bar) in band.bars.enumerated() where bar.sightings > 0 {
        let left = -half + Double(place) * slot
        let tall = Double(bar.sightings) / highest * (height.upperBound - height.lowerBound)
        boxes.append(
          Box(
            id: bar.id,
            x: left + 0.15 * slot..<left + 0.85 * slot,
            y: height.lowerBound..<height.lowerBound + tall,
            z: middle - 0.06..<middle + 0.06))
      }
    }
    width = -half...half
    self.boxes = boxes
  }
}

nonisolated extension ClosedRange<Double> {
  /// The range as a scale takes the one it draws in.
  fileprivate var points: ClosedRange<CGFloat> { CGFloat(lowerBound)...CGFloat(upperBound) }
}

/// A box, as the three faces the fixed pose shows: the front, the top and the right side. A
/// `RectangleMark` in a `Chart3D` is flat: it takes a range on two axes and one value on the third.
private struct ChannelBox: Chart3DContent {
  let box: ChannelsScene.Box

  var body: some Chart3DContent {
    face(
      RectangleMark(
        x: .value("channel", box.x), y: .value("sightings", box.y),
        z: .value("band", box.z.upperBound)),
      .wifi)
    face(
      RectangleMark(
        x: .value("channel", box.x), y: .value("sightings", box.y.upperBound),
        z: .value("band", box.z)),
      .wifi.mix(with: .text, by: 0.6))
    face(
      RectangleMark(
        x: .value("channel", box.x.upperBound), y: .value("sightings", box.y),
        z: .value("band", box.z)),
      .wifi.mix(with: .ground, by: 0.55))
  }

  /// Matte, so each face keeps its color: a metal one takes the color of what it reflects, and a
  /// smooth one shines white.
  private func face(_ mark: RectangleMark, _ color: Color) -> some Chart3DContent {
    mark.foregroundStyle(color).metalness(0).roughness(1)
  }
}
