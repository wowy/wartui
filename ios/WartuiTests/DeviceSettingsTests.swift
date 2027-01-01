// A Release build has no sample model.
#if DEBUG
  import Foundation
  import Testing
  import WartuiCore

  @testable import Wartui

  @MainActor
  struct DeviceSettingsTests {
    private let settings = SampleModel.connected.settings

    private func card(_ row: SettingsRow) throws -> RowCard {
      try #require(settings.rows.first { $0.row == row })
    }

    @Test func `device's settings are its own rows alone, in the core's order`() {
      var settings = settings
      #expect(
        settings.deviceRows.map(\.row) == [
          .pool, .planner, .sparseNodes, .fan, .wardriveEsp, .sdLog, .sdSpeed, .gpsRate,
        ])

      settings.rows.reverse()
      #expect(
        settings.deviceRows.map(\.row) == [
          .gpsRate, .sdSpeed, .sdLog, .wardriveEsp, .fan, .sparseNodes, .planner, .pool,
        ])
    }

    @Test func `each of the device's rows has its label`() {
      #expect(
        settings.deviceRows.map { $0.row.deviceLabel.map { String(localized: $0) } } == [
          "channels", "scan plan", "sparse nodes", "fan", "wardrive esp", "sd debug log",
          "sd speed", "gps update rate",
        ])
    }

    @Test(arguments: [(false, true), (true, false), (true, true), (false, false)])
    func `row steps only the ways the core says it can`(down: Bool, up: Bool) throws {
      var card = try card(.fan)
      card.canStepDown = down
      card.canStepUp = up

      #expect((card.step(by: -1) { _ in } != nil) == down)
      #expect((card.step(by: 1) { _ in } != nil) == up)
    }

    @Test(arguments: [Int8(-1), 1])
    func `row sends one step of its own when stepped`(delta: Int8) throws {
      var sent: [SettingsIntent] = []

      try card(.fan).step(by: delta) { sent.append($0) }?()

      #expect(sent == [.step(row: .fan, delta: delta)])
    }

    @Test func `bar shows DONE when nothing is staged, and DISCARD and APPLY when something is`() {
      #expect(settings.bar == .done)
      #expect(SampleModel.settingsChanged.settings.bar == .discardAndApply)
    }

    @Test func `forget question is the core's first line over the rest, a paragraph each`() throws {
      var card = try #require(SampleModel.connected.device.bridge)
      card.forgetConfirm = ["forget every pairing?", "the link ends.", "pair again."].map {
        TextLine(text: $0, tone: .text)
      }

      let question = ForgetQuestion(card)

      #expect(question.title == "forget every pairing?")
      #expect(question.message == "the link ends.\n\npair again.")
    }

    @Test(arguments: [(HostForm.phone, "iPhone"), (.tablet, "iPad")])
    func `pairing footers name the host the app runs on`(form: HostForm, noun: String) {
      #expect(
        String(localized: form.pairingFooter)
          == "to pair another phone or computer, disconnect this \(noun), power-cycle the device, "
          + "then pair within 2 minutes.")
      #expect(
        String(localized: form.forgetFooter)
          == "the device forgets every phone and computer, this \(noun) included. you then pair "
          + "each one again.")
    }
  }
#endif
