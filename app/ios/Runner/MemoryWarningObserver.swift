import Foundation
import UIKit

/// Observes UIApplication memory warnings and lifecycle transitions (background / terminate)
/// to trigger immediate cache trimming and atomic autosave before iOS evicts the app from RAM.
final class MemoryWarningObserver {
  private var tokens: [NSObjectProtocol] = []

  init(
    onPressure: @escaping (Int) -> Void,
    onSaveState: @escaping () -> Void = {}
  ) {
    let center = NotificationCenter.default
    tokens.append(
      center.addObserver(
        forName: UIApplication.didReceiveMemoryWarningNotification,
        object: nil,
        queue: .main
      ) { _ in
        onSaveState()
        onPressure(80)
      }
    )
    tokens.append(
      center.addObserver(
        forName: UIApplication.didEnterBackgroundNotification,
        object: nil,
        queue: .main
      ) { _ in
        onSaveState()
      }
    )
    tokens.append(
      center.addObserver(
        forName: UIApplication.willTerminateNotification,
        object: nil,
        queue: .main
      ) { _ in
        onSaveState()
      }
    )
  }

  deinit {
    let center = NotificationCenter.default
    for token in tokens {
      center.removeObserver(token)
    }
  }
}
