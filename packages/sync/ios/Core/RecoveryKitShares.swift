#if os(macOS)
import AppKit

public final class RecoveryKitShares: NSObject, NSSharingServicePickerDelegate {
  private struct Share {
    let picker: NSSharingServicePicker
    let kit: URL
    let epochs: RecoveryGrant.Epochs
  }

  private let grant: RecoveryGrant
  private let kits: TemporaryRecoveryKits
  private var open: [ObjectIdentifier: Share] = [:]

  public init(grant: RecoveryGrant, kits: TemporaryRecoveryKits) {
    self.grant = grant
    self.kits = kits
  }

  public var openCount: Int {
    dispatchPrecondition(condition: .onQueue(.main))
    return open.count
  }

  public func picker(sharing kit: URL, for epochs: RecoveryGrant.Epochs) -> NSSharingServicePicker {
    dispatchPrecondition(condition: .onQueue(.main))
    let picker = NSSharingServicePicker(items: [kit])
    picker.delegate = self
    open[ObjectIdentifier(picker)] = Share(picker: picker, kit: kit, epochs: epochs)
    return picker
  }

  public func closeAll() {
    dispatchPrecondition(condition: .onQueue(.main))
    let shares = Array(open.values)
    open = [:]
    for share in shares {
      kits.remove(containing: share.kit)
      share.picker.close()
    }
  }

  public func sharingServicePicker(_ sharingServicePicker: NSSharingServicePicker, sharingServicesForItems items: [Any], proposedSharingServices proposedServices: [NSSharingService]) -> [NSSharingService] {
    guard let share = open[ObjectIdentifier(sharingServicePicker)], grant.isValid(share.epochs) else { return [] }
    return proposedServices
  }

  public func sharingServicePicker(_ sharingServicePicker: NSSharingServicePicker, didChoose service: NSSharingService?) {
    guard let share = open.removeValue(forKey: ObjectIdentifier(sharingServicePicker)) else { return }
    if service == nil || !grant.isValid(share.epochs) { kits.remove(containing: share.kit) }
  }
}
#endif
