# A relay for Live Activities

iOS stops an app soon after its user leaves it. After that only a notification through Apple can change a Live Activity, and Apple takes those only with a key of SpO2's developer. Whoever holds that key can write to every copy of the app, so it can't be in a program that anyone can download. A small relay holds it instead. The server sends the relay a reading, and the relay hands it to Apple.

- The iPhone gives its activity's address to the server over the paired connection. The relay never learns who paired with what.
- The server seals each reading with a key that the iPhone made for this activity and gave to the server alone. Neither the relay nor Apple can read a reading or make a false one. They can hold one back or repeat an old one. The relay takes nothing that isn't sealed.
- Cloudflare sees the IP address of the computer, the activity's address, and when something is sent. The relay saves and logs none of it. Nothing is sent unless the user starts a Live Activity.
- An activity's address is a long random number, so the relay needs no accounts. Someone who learns it can blank that activity until the next reading.
- The relay is a Cloudflare Worker in `relay/`, in JavaScript. That is an exception to [0005](0005-rust-only.md): it is one short file, and Workers run JavaScript without a build.
- Updates have the priority that doesn't count towards iOS's limit. In return iOS holds them back while the iPhone sleeps, and shows the newest one when it wakes.
- If the relay is gone, the app works as before, and the activity says how old its reading is.
