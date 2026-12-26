# SSH is the only connection between client and server

A client reaches a server on another computer by running the system's `ssh`, which starts `spo2` there and reads its output. We considered a listener on a network port, which answers faster but needs its own security, and a shared service, which works while a server is offline but moves history off the computer it belongs to. SSH reuses logins people already have, opens no port and never shows SpO2 a key. The cost is a short connection delay and needing a login on every server.

Changed by [0004](0004-paired-clients-connect-directly.md): a paired client may also read a server directly.
