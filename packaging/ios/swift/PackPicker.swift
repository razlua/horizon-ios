// The pack screen's Import → Choose a file (crates/horizon-client-render/src/pack_screen/phone.rs):
// the system's file picker over the game, for .zip files. Each file picked comes back to the game
// as a copy in the app's temporary folder (`hz_pack_picked`, crates/horizon-threads/src/
// ios_launcher.rs); the game checks it, puts it in resourcepacks/ and removes the copy.
import UIKit
import UniformTypeIdentifiers

/// The game's side: one picked file's path.
@_silgen_name("hz_pack_picked")
func hzPackPicked(_ path: UnsafePointer<CChar>)

private final class PackPicker: NSObject, UIDocumentPickerDelegate {
    static let shared = PackPicker()

    func documentPicker(_ controller: UIDocumentPickerViewController,
                        didPickDocumentsAt urls: [URL]) {
        for url in urls {
            url.path(percentEncoded: false).withCString { hzPackPicked($0) }
        }
    }
}

/// Shows the picker over the game. False when there is nothing to show it over.
@_cdecl("hz_pick_packs")
public func hzPickPacks() -> Bool {
    guard let top = topController() else {
        return false
    }
    // As copies: the files are the game's to read and remove, wherever they were.
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.zip], asCopy: true)
    picker.allowsMultipleSelection = true
    picker.delegate = PackPicker.shared
    top.present(picker, animated: true)
    return true
}
