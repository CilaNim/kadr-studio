import Foundation
import UIKit

/// Observes UIApplication memory warnings and forwards critical pressure level (80)
/// to the Rust FrameCache/ThumbnailCache trim handler.
final class MemoryWarningObserver {
  private var token: NSObjectProtocol?

  init(onPressure: @escaping (Int) -> Void) {
    token = NotificationCenter.default.addObserver(
      forName: UIApplication.didReceiveMemoryWarningNotification,
      object: nil,
      queue: .main
    ) { _ in
      onPressure(80)
    }
  }

  deinit {
    if let token = token {
      NotificationCenter.default.removeObserver(token)
    }
  }
}
