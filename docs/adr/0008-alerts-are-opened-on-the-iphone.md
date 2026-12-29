# Alerts are opened on the iPhone

An iPhone can get a notification when a reading of a paired computer is past a limit. The user sets the limits in the app, for each computer. The computer watches them itself, as iOS stops the app, and sends an alert through the relay of [0007](0007-a-relay-for-live-activities.md) and Apple.

- The computer seals each alert. The relay and Apple see that a computer sends one to an iPhone, and when, but not which reading or how high. In the clear it says only that one of your computers is past a limit, which is also what the iPhone shows if it can't open an alert.
- iOS runs a small extension of the app to open an alert before it is shown. It tries the key of each paired computer, so the alert needn't say whose it is. The extension is in Swift, as in [0006](0006-swift-only-for-widgets.md).
- The iPhone makes the key for alerts from its private key for that computer, so there is no other secret to keep. The computer can't get the private key from it.
- The limits stay on the iPhone and the computer. The relay never has them.
- The computer compares the average of 30 seconds, so a short spike is no alert. It sends the next one for the same reading only once the average of a minute was back, and no sooner than ten minutes after the last.
- Nobody is told when a computer goes offline. It can't send that itself, and the relay keeps nothing that could notice.
