# Swift only for widgets and the Live Activity

This changes [0005](0005-rust-only.md) for the iPhone app. Apple offers widgets, Live Activities and their buttons to Swift alone, so `ios/swift` draws them. Reading a server stays in Rust, which the Swift calls.

- `bundle` runs the Swift compiler itself, so there is no Xcode project to keep up to date.
- The widgets are a program of their own. The app gives them the paired servers and the theme through the keychain, which needs no App Group.
- A widget connects to its servers itself, about every 15 minutes if iOS allows it.
- A Live Activity gets readings while the app is open and for 25 seconds after. iOS then stops the app, and the activity shows how old its reading is, with a button to read again. To keep it live, something would have to send notifications through Apple, with a key that no server should hold.
