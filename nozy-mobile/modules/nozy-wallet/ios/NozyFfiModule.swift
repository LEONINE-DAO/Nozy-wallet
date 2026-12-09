import ExpoModulesCore
import Foundation

private let nu5OrchardMainnet: UInt64 = 1_687_104
private let minFreeBytes: Int64 = 256 * 1024 * 1024

internal final class NozyModuleException: Exception {
  private let detail: String

  init(_ detail: String) {
    self.detail = detail
    super.init()
  }

  override var reason: String {
    detail
  }
}

public class NozyFfiModule: Module {
#if NOZY_FFI_LINKED
  public func definition() -> ModuleDefinition {
    Name("NozyFfi")

    Function("walletPaths") { () -> [String: String] in
      nozyWalletPaths()
    }

    Function("lockWallet") {}

    Function("nativeLibReady") { () -> Bool in
      true
    }

    AsyncFunction("generateMnemonic") { () throws -> String in
      try ffiGenerateMnemonic()
    }

    AsyncFunction("validateMnemonic") { (mnemonic: String) throws in
      try ffiValidateMnemonic(mnemonic)
    }

    AsyncFunction("orchardUnifiedAddress") { (mnemonic: String, account: Int) throws -> [String: String] in
      try ffiOrchardUnifiedAddress(mnemonic, account)
    }

    AsyncFunction("lwdGetInfo") { (lightwalletdUrl: String) throws -> [String: Any] in
      try ffiLwdGetInfo(lightwalletdUrl)
    }

    Function("readSyncProgress") { (walletDataDir: String) -> String in
      let url = URL(fileURLWithPath: walletDataDir).appendingPathComponent("sync_progress.json")
      return (try? String(contentsOf: url, encoding: .utf8)) ?? ""
    }

    AsyncFunction("lwdSyncCompactToTip") { (lightwalletdUrl: String, compactDbPath: String, startFloor: Double?) throws -> Int in
      try ffiLwdSyncCompactToTip(lightwalletdUrl, compactDbPath, startFloor)
    }

    AsyncFunction("lwdGetLatestTreeState") { (lightwalletdUrl: String) throws -> [String: Any] in
      try ffiLwdGetLatestTreeState(lightwalletdUrl)
    }

    AsyncFunction("lwdSendTransaction") { (lightwalletdUrl: String, rawTxHex: String) throws in
      try ffiLwdSendTransaction(lightwalletdUrl, rawTxHex)
    }

    AsyncFunction("saplingStatus") { (walletDataDir: String) throws -> [String: Any] in
      try ffiSaplingStatus(walletDataDir)
    }

    AsyncFunction("saplingScan") { (mnemonic: String, walletDataDir: String, compactDbPath: String, startFloor: Double?, full: Bool) throws -> [String: Any] in
      try ffiSaplingScan(mnemonic, walletDataDir, compactDbPath, startFloor, full)
    }

    AsyncFunction("orchardScan") { (mnemonic: String, walletDataDir: String, compactDbPath: String, startFloor: Double?, maxAccount: Int, full: Bool) throws -> [String: Any] in
      try ffiOrchardScan(mnemonic, walletDataDir, compactDbPath, startFloor, maxAccount, full)
    }

    AsyncFunction("orchardBackfillMemos") { (mnemonic: String, walletDataDir: String, lightwalletdUrl: String) throws -> Int in
      try ffiOrchardBackfillMemos(mnemonic, walletDataDir, lightwalletdUrl)
    }

    AsyncFunction("orchardSendPayment") { (mnemonic: String, walletDataDir: String, lightwalletdUrl: String, recipient: String, amountZec: Double, memo: String, priority: Bool?, marginalFee: Double?) throws -> String in
      try ffiOrchardSendPayment(mnemonic, walletDataDir, lightwalletdUrl, recipient, amountZec, memo, priority, marginalFee)
    }

    AsyncFunction("orchardStatus") { (walletDataDir: String) throws -> [String: Any] in
      try ffiOrchardStatus(walletDataDir)
    }

    AsyncFunction("saplingShield") { (mnemonic: String, walletDataDir: String, compactDbPath: String, zebraUrl: String, lightwalletdUrl: String, dryRun: Bool, noBroadcast: Bool) throws -> [String: Any] in
      try ffiSaplingShield(mnemonic, walletDataDir, compactDbPath, zebraUrl, lightwalletdUrl, dryRun, noBroadcast)
    }

    AsyncFunction("voteCalendarInfo") { () throws -> [String: String] in
      try ffiVoteCalendarInfo()
    }

    AsyncFunction("voteExportNotes") { (mnemonic: String, walletDataDir: String, network: String) throws -> [String: Any] in
      try ffiVoteExportNotes(mnemonic, walletDataDir, network)
    }

    AsyncFunction("giftCardBuy") { (mnemonic: String, walletDataDir: String, zebraUrl: String, amountZec: Double, label: String) throws -> String in
      try ffiGiftCardBuy(mnemonic, walletDataDir, zebraUrl, amountZec, label)
    }

    AsyncFunction("giftCardRedeem") { (mnemonic: String, walletDataDir: String, zebraUrl: String, claimCode: String) throws -> String in
      try ffiGiftCardRedeem(mnemonic, walletDataDir, zebraUrl, claimCode)
    }

    AsyncFunction("giftCardList") { (walletDataDir: String, limit: Double) throws -> String in
      try ffiGiftCardList(walletDataDir, limit)
    }

    AsyncFunction("giftCardCancel") { (walletDataDir: String, giftId: String) throws -> String in
      try ffiGiftCardCancel(walletDataDir, giftId)
    }

    AsyncFunction("voteSignDelegation") { (mnemonic: String, requestJson: String) throws -> [String: Any] in
      try ffiVoteSignDelegation(mnemonic, requestJson)
    }
  }
#else
  public func definition() -> ModuleDefinition {
    Name("NozyFfi")

    Function("walletPaths") { () -> [String: String] in
      nozyWalletPaths()
    }

    Function("lockWallet") {}

    Function("nativeLibReady") { () -> Bool in
      false
    }
  }
#endif
}

private func nozyDocumentsDir() throws -> URL {
  let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    .appendingPathComponent("nozy")
  try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
  try? FileManager.default.setAttributes(
    [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
    ofItemAtPath: dir.path
  )
  return dir
}

private func liveCompactDbPath(_ compactDbPath: String) throws -> String {
  let dir = try nozyDocumentsDir()
  let live = dir.appendingPathComponent("lwd_compact.sqlite").path
  if compactDbPath.hasPrefix(dir.path) {
    return compactDbPath
  }
  return live
}

private func nozyWalletPaths() -> [String: String] {
  let dir = (try? nozyDocumentsDir()) ?? FileManager.default.urls(
    for: .documentDirectory, in: .userDomainMask
  )[0].appendingPathComponent("nozy")
  return [
    "walletDataDir": dir.path,
    "compactDbPath": dir.appendingPathComponent("lwd_compact.sqlite").path
  ]
}

#if NOZY_FFI_LINKED
private func ffiGenerateMnemonic() throws -> String {
  try wrap { try generateMnemonic() }
}

private func ffiValidateMnemonic(_ mnemonic: String) throws {
  try wrap { try validateMnemonic(mnemonic: mnemonic) }
}

private func ffiOrchardUnifiedAddress(_ mnemonic: String, _ account: Int) throws -> [String: String] {
  try wrap {
    let ua = try orchardUnifiedAddress(mnemonic: mnemonic, account: UInt32(account))
    return ["address": ua.address, "network": ua.network]
  }
}

private func ffiLwdGetInfo(_ lightwalletdUrl: String) throws -> [String: Any] {
  try wrap {
    let info = try lwdGetInfo(lightwalletdUrl: lightwalletdUrl)
    return [
      "version": info.version,
      "chain_name": info.chainName,
      "block_height": Int(info.blockHeight),
      "estimated_height": Int(info.estimatedHeight),
    ]
  }
}

private func ffiLwdSyncCompactToTip(_ lightwalletdUrl: String, _ compactDbPath: String, _ startFloor: Double?) throws -> Int {
  try wrap {
    let height: UInt64
    if let startFloor, startFloor.isFinite, startFloor > 0 {
      let raw = UInt64(startFloor.rounded(.down))
      height = raw >= nu5OrchardMainnet ? raw : nu5OrchardMainnet
    } else {
      height = nu5OrchardMainnet
    }
    let dbPath = try liveCompactDbPath(compactDbPath)
    let url = URL(fileURLWithPath: dbPath)
    let parent = url.deletingLastPathComponent()
    try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
    let avail = freeBytes(at: parent)
    if avail >= 0 && avail < minFreeBytes && FileManager.default.fileExists(atPath: dbPath) {
      try? FileManager.default.removeItem(atPath: dbPath)
      try? FileManager.default.removeItem(atPath: dbPath + "-wal")
      try? FileManager.default.removeItem(atPath: dbPath + "-shm")
    }
    return Int(try lwdSyncCompactToTip(
      lightwalletdUrl: lightwalletdUrl,
      compactDbPath: dbPath,
      startFloor: height
    ))
  }
}

private func ffiLwdGetLatestTreeState(_ lightwalletdUrl: String) throws -> [String: Any] {
  try wrap {
    let ts = try lwdGetLatestTreeState(lightwalletdUrl: lightwalletdUrl)
    return [
      "network": ts.network,
      "height": Int(ts.height),
      "hash": ts.hash,
      "time": Int(ts.time),
      "sapling_tree": ts.saplingTree,
      "orchard_tree": ts.orchardTree,
    ]
  }
}

private func ffiLwdSendTransaction(_ lightwalletdUrl: String, _ rawTxHex: String) throws {
  try wrap { () throws -> Void in
    try lwdSendTransaction(lightwalletdUrl: lightwalletdUrl, rawTxHex: rawTxHex)
  }
}

private func ffiSaplingStatus(_ walletDataDir: String) throws -> [String: Any] {
  try wrap {
    let s = try saplingStatus(walletDataDir: walletDataDir)
    var row: [String: Any] = [:]
    row["unspent_notes"] = Int(s.unspentNotes)
    row["with_rseed"] = Int(s.withRseed)
    row["ready_to_shield"] = Int(s.readyToShield)
    row["unspent_zatoshis"] = Int(s.unspentZatoshis)
    row["unspent_zec"] = s.unspentZec
    row["fee_zatoshis"] = Int(s.feeZatoshis)
    row["fee_zec"] = s.feeZec
    row["has_legacy_balance"] = s.hasLegacyBalance
    row["message"] = s.message
    return row
  }
}

private func ffiSaplingScan(_ mnemonic: String, _ walletDataDir: String, _ compactDbPath: String, _ startFloor: Double?, _ full: Bool) throws -> [String: Any] {
  try wrap {
    let s = try saplingScan(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      compactDbPath: compactDbPath,
      startFloor: heightFloor(startFloor),
      full: full
    )
    var row: [String: Any] = [:]
    row["blocks_scanned"] = Int(s.blocksScanned)
    row["outputs_seen"] = Int(s.outputsSeen)
    row["notes_discovered"] = Int(s.notesDiscovered)
    row["notes_marked_spent"] = Int(s.notesMarkedSpent)
    row["range_start"] = Int(s.rangeStart)
    row["range_end"] = Int(s.rangeEnd)
    row["unspent_zatoshis"] = Int(s.unspentZatoshis)
    row["unspent_notes"] = Int(s.unspentNotes)
    row["message"] = s.message
    return row
  }
}

private func ffiOrchardScan(_ mnemonic: String, _ walletDataDir: String, _ compactDbPath: String, _ startFloor: Double?, _ maxAccount: Int, _ full: Bool) throws -> [String: Any] {
  try wrap {
    let s = try orchardScan(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      compactDbPath: compactDbPath,
      startFloor: heightFloor(startFloor),
      maxAccount: UInt32(maxAccount),
      full: full
    )
    var row: [String: Any] = [:]
    row["blocks_scanned"] = Int(s.blocksScanned)
    row["actions_seen"] = Int(s.actionsSeen)
    row["orchard_actions_seen"] = Int(s.orchardActionsSeen)
    row["ironwood_actions_seen"] = Int(s.ironwoodActionsSeen)
    row["notes_discovered"] = Int(s.notesDiscovered)
    row["orchard_notes_discovered"] = Int(s.orchardNotesDiscovered)
    row["ironwood_notes_discovered"] = Int(s.ironwoodNotesDiscovered)
    row["notes_marked_spent"] = Int(s.notesMarkedSpent)
    row["range_start"] = Int(s.rangeStart)
    row["range_end"] = Int(s.rangeEnd)
    row["unspent_zatoshis"] = Int(s.unspentZatoshis)
    row["unspent_zec"] = s.unspentZec
    row["unspent_notes"] = Int(s.unspentNotes)
    row["message"] = s.message
    return row
  }
}

private func ffiOrchardBackfillMemos(_ mnemonic: String, _ walletDataDir: String, _ lightwalletdUrl: String) throws -> Int {
  try wrap {
    Int(try orchardBackfillMemos(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      lightwalletdUrl: lightwalletdUrl
    ))
  }
}

private func ffiOrchardSendPayment(_ mnemonic: String, _ walletDataDir: String, _ lightwalletdUrl: String, _ recipient: String, _ amountZec: Double, _ memo: String, _ priority: Bool?, _ marginalFee: Double?) throws -> String {
  try wrap {
    let pay = priority ?? true
    let marginal = Int64(marginalFee ?? 0)
    let choice: String
    if marginal > 0 {
      choice = "{\"priority\":\(pay),\"marginal_fee\":\(marginal)}"
    } else {
      choice = "{\"priority\":\(pay)}"
    }
    let feeFile = URL(fileURLWithPath: walletDataDir).appendingPathComponent("fee_inclusion.json")
    try? choice.data(using: .utf8)?.write(to: feeFile)
    return try orchardSendPayment(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      lightwalletdUrl: lightwalletdUrl,
      recipient: recipient,
      amountZec: amountZec,
      memo: memo
    )
  }
}

private func ffiOrchardStatus(_ walletDataDir: String) throws -> [String: Any] {
  try wrap {
    let s = try orchardStatus(walletDataDir: walletDataDir)
    var notes: [[String: Any]] = []
    for n in s.notes {
      var note: [String: Any] = [:]
      note["txid"] = n.txid
      note["block_height"] = Int(n.blockHeight)
      note["value_zec"] = n.valueZec
      note["spent"] = n.spent
      note["pool"] = n.pool
      if let memo = n.memo {
        note["memo"] = memo
      }
      notes.append(note)
    }
    var row: [String: Any] = [:]
    row["unspent_zatoshis"] = Int(s.unspentZatoshis)
    row["unspent_zec"] = s.unspentZec
    row["unspent_notes"] = Int(s.unspentNotes)
    row["notes"] = notes
    row["message"] = s.message
    return row
  }
}

private func ffiSaplingShield(_ mnemonic: String, _ walletDataDir: String, _ compactDbPath: String, _ zebraUrl: String, _ lightwalletdUrl: String, _ dryRun: Bool, _ noBroadcast: Bool) throws -> [String: Any] {
  try wrap {
    let s = try saplingShield(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      compactDbPath: compactDbPath,
      zebraUrl: zebraUrl,
      lightwalletdUrl: lightwalletdUrl,
      dryRun: dryRun,
      noBroadcast: noBroadcast
    )
    var row: [String: Any] = [:]
    row["dry_run"] = s.dryRun
    row["broadcast"] = s.broadcast
    row["fee_zatoshis"] = Int(s.feeZatoshis)
    row["candidate_notes"] = Int(s.candidateNotes)
    row["candidate_zatoshis"] = Int(s.candidateZatoshis)
    row["message"] = s.message
    if let txid = s.txid { row["txid"] = txid }
    if let value = s.shieldedValueZatoshis { row["shielded_value_zatoshis"] = Int(value) }
    if let expiry = s.expiryHeight { row["expiry_height"] = Int(expiry) }
    return row
  }
}

private func ffiVoteCalendarInfo() throws -> [String: String] {
  try wrap {
    let c = voteCalendarInfo()
    return [
      "snapshot_utc": c.snapshotUtc,
      "vote_start_utc": c.voteStartUtc,
      "vote_end_utc": c.voteEndUtc,
      "forum_url": c.forumUrl,
      "tally_url": c.tallyUrl,
      "message": c.message,
    ]
  }
}

private func ffiVoteExportNotes(_ mnemonic: String, _ walletDataDir: String, _ network: String) throws -> [String: Any] {
  try wrap {
    let v = try voteExportNotes(mnemonic: mnemonic, walletDataDir: walletDataDir, network: network)
    var row: [String: Any] = [:]
    row["format"] = v.format
    row["network"] = v.network
    row["note_count"] = Int(v.noteCount)
    row["total_value_zat"] = Int(v.totalValueZat)
    row["seed_fingerprint_hex"] = v.seedFingerprintHex
    row["notes_json"] = v.notesJson
    row["message"] = v.message
    return row
  }
}

private func ffiGiftCardBuy(_ mnemonic: String, _ walletDataDir: String, _ zebraUrl: String, _ amountZec: Double, _ label: String) throws -> String {
  try wrap {
    try giftCardBuy(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      zebraUrl: zebraUrl,
      amountZec: amountZec,
      label: label
    )
  }
}

private func ffiGiftCardRedeem(_ mnemonic: String, _ walletDataDir: String, _ zebraUrl: String, _ claimCode: String) throws -> String {
  try wrap {
    try giftCardRedeem(
      mnemonic: mnemonic,
      walletDataDir: walletDataDir,
      zebraUrl: zebraUrl,
      claimCode: claimCode
    )
  }
}

private func ffiGiftCardList(_ walletDataDir: String, _ limit: Double) throws -> String {
  try wrap { try giftCardList(walletDataDir: walletDataDir, limit: UInt32(limit)) }
}

private func ffiGiftCardCancel(_ walletDataDir: String, _ giftId: String) throws -> String {
  try wrap { try giftCardCancel(walletDataDir: walletDataDir, giftId: giftId) }
}

private func ffiVoteSignDelegation(_ mnemonic: String, _ requestJson: String) throws -> [String: Any] {
  try wrap {
    let v = try voteSignDelegation(mnemonic: mnemonic, requestJson: requestJson)
    var row: [String: Any] = [:]
    row["format"] = v.format
    row["round_id"] = v.roundId
    row["bundle_index"] = Int(v.bundleIndex)
    row["sighash_hex"] = v.sighashHex
    row["spend_auth_sig_hex"] = v.spendAuthSigHex
    row["sig_json"] = v.sigJson
    row["message"] = v.message
    return row
  }
}

private func heightFloor(_ startFloor: Double?) -> UInt64? {
  guard let startFloor, startFloor >= 0 else { return nil }
  return UInt64(startFloor)
}

private func freeBytes(at url: URL) -> Int64 {
  let values = try? url.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
  return values?.volumeAvailableCapacityForImportantUsage ?? -1
}

private func ffiErrorMessage(_ error: Error) -> String {
  let mirror = Mirror(reflecting: error)
  for child in mirror.children {
    if let text = child.value as? String {
      let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
      if !trimmed.isEmpty {
        return trimmed
      }
    }
  }
  let described = String(describing: error)
  if let start = described.range(of: "Message(\""),
     let end = described.range(of: "\")", range: start.upperBound..<described.endIndex) {
    let inner = String(described[start.upperBound..<end.lowerBound])
    if !inner.isEmpty {
      return inner
    }
  }
  let localized = error.localizedDescription
  let generic =
    localized.isEmpty
    || localized.localizedCaseInsensitiveContains("couldn't be completed")
    || localized.localizedCaseInsensitiveContains("couldn’t be completed")
    || localized.localizedCaseInsensitiveContains("NozyFfi")
  if generic {
    return described.isEmpty ? "nozy-ffi error" : described
  }
  return localized
}

private func wrap<T>(_ body: () throws -> T) throws -> T {
  do {
    return try body()
  } catch {
    let message = ffiErrorMessage(error)
    if message.contains("ENOSPC") || message.lowercased().contains("no space") {
      throw NozyModuleException(
        "Phone storage is full. Compact cache was filling from genesis; free space and sync from wallet birthday."
      )
    }
    throw NozyModuleException(message.isEmpty ? "nozy-ffi error" : message)
  }
}
#endif
