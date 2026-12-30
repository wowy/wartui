import Accessibility
import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct ChannelsTests {
  /// Two 2.4 GHz channels, two 5 GHz ones and a 6 GHz one whose number repeats the first's.
  private let bars = [
    ChannelBar(channel: 1, sightings: 40, startsBand: true, guide: false),
    ChannelBar(channel: 6, sightings: 0, startsBand: false, guide: true),
    ChannelBar(channel: 36, sightings: 20, startsBand: true, guide: false),
    ChannelBar(channel: 40, sightings: 1, startsBand: false, guide: false),
    ChannelBar(channel: 1, sightings: 10, startsBand: true, guide: false),
  ]
  private let names = ["2.4", "5 GHz", "6 GHz"]

  private func channels(_ bands: [ChannelBand]) -> [[UInt8]] {
    bands.map { $0.bars.map(\.channel) }
  }

  @Test func `split gives no band when there is no bar`() {
    #expect(ChannelBand.split([], names: names).isEmpty)
  }

  @Test func `split gives one band when only the first bar starts one`() {
    #expect(channels(ChannelBand.split(Array(bars.prefix(2)))) == [[1, 6]])
  }

  @Test func `split starts a band at each bar that says so`() {
    let bands = ChannelBand.split(bars, names: names)

    #expect(channels(bands) == [[1, 6], [36, 40], [1]])
    #expect(bands.map(\.name) == names)
  }

  @Test func `split starts a band at the first bar when it does not say so`() {
    let bands = ChannelBand.split(Array(bars.dropFirst()))

    #expect(channels(bands) == [[6], [36, 40], [1]])
    #expect(bands.first?.bars.first?.isLabeled == true)
  }

  @Test func `split names no band past the names it is given`() {
    #expect(ChannelBand.split(bars, names: ["2.4"]).map(\.name) == ["2.4", nil, nil])
  }

  @Test func `split keeps each bar apart when a channel repeats`() {
    #expect(ChannelBand.split(bars).flatMap(\.bars).map(\.id) == [0, 1, 2, 3, 4])
  }

  /// 2.4 GHz and the three runs of 5 GHz, as the core sends them.
  private let core = ChannelBand.split(
    [(1, true), (6, false), (36, true), (52, false), (100, true), (149, true), (165, false)]
      .map { ChannelBar(channel: $0.0, sightings: 1, startsBand: $0.1, guide: false) },
    names: ["2.4", "5 GHz", "5 GHz", "5 GHz"])

  @Test func `split names a run by its first channel when its band has another`() {
    #expect(core.map(\.runName) == ["2.4", "5 GHz 36", "5 GHz 100", "5 GHz 149"])
    #expect(core.map(\.name) == ["2.4", "5 GHz", "5 GHz", "5 GHz"])
  }

  @Test func `label stands once under all of a band's runs`() {
    #expect(
      BandLabel.labels(for: core) == [
        BandLabel(name: "2.4", places: 0...1), BandLabel(name: "5 GHz", places: 2...6),
      ])
  }

  @Test func `label is left out when a band has no name`() {
    #expect(BandLabel.labels(for: ChannelBand.split(bars)).isEmpty)
  }

  @Test func `descriptor tells a band's runs apart`() {
    let chart = ChannelsDescriptor(bands: core).makeChartDescriptor()

    #expect(chart.series.map(\.name) == ["2.4", "5 GHz 36", "5 GHz 100", "5 GHz 149"])
  }

  @Test func `descriptor holds a series for each band`() {
    let chart = ChannelsDescriptor(bands: ChannelBand.split(bars, names: names))
      .makeChartDescriptor()

    #expect(chart.series.map(\.name) == names)
    #expect(chart.series.allSatisfy { !$0.isContinuous })
    #expect(
      chart.series.map { $0.dataPoints.map(\.label) } == [
        ["channel 1, 2.4", "channel 6, 2.4"],
        ["channel 36, 5 GHz", "channel 40, 5 GHz"],
        ["channel 1, 6 GHz"],
      ])
    // Underscored: the header refines `number` for Swift, and no Swift name replaces it.
    #expect(
      chart.series.map { $0.dataPoints.map(\.yValue?.__number) } == [[40, 0], [20, 1], [10]])
  }

  @Test func `descriptor axes read a place as its channel and a height as its count`() throws {
    let chart = ChannelsDescriptor(bands: ChannelBand.split(bars)).makeChartDescriptor()
    let places = try #require(chart.xAxis as? AXNumericDataAxisDescriptor)
    let counts = try #require(chart.yAxis)

    #expect(places.range == 0...4)
    #expect(places.valueDescriptionProvider(2) == "channel 36")
    #expect(counts.range == 0...40)
    #expect(counts.valueDescriptionProvider(1) == "1 sighting")
    #expect(counts.valueDescriptionProvider(40) == "40 sightings")
  }

  @Test func `descriptor holds no series when there is no bar`() {
    #expect(ChannelsDescriptor(bands: []).makeChartDescriptor().series.isEmpty)
  }

  @Test func `scene stands each band behind the one before it`() {
    let scene = ChannelsScene(
      bands: ChannelBand.split(bars), size: CGSize(width: 300, height: 150))
    let nearest = scene.boxes.map(\.z.upperBound)

    #expect(nearest == nearest.sorted(by: >))
    #expect(Set(nearest).count == 3)
  }

  @Test func `scene draws a box as tall as its share of the highest count`() throws {
    let scene = ChannelsScene(
      bands: ChannelBand.split(bars), size: CGSize(width: 300, height: 150))
    let tallest = try #require(scene.boxes.first { $0.id == 0 }).y
    let half = try #require(scene.boxes.first { $0.id == 2 }).y

    #expect(tallest.upperBound == scene.height.upperBound)
    #expect(abs((half.upperBound - half.lowerBound) * 2 - 0.84) < 1e-9)
  }

  @Test func `scene draws no box when a channel has no sighting`() {
    let scene = ChannelsScene(
      bands: ChannelBand.split(bars), size: CGSize(width: 300, height: 150))

    #expect(scene.boxes.map(\.id) == [0, 2, 3, 4])
  }
}
