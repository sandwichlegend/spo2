# Releasing

A release is a pull request that raises the version, one command that drafts the release, and a look at the draft before it is public.

## Set up a Mac once

1. Install a `Developer ID Application` certificate in your keychain. Set `SIGN_IDENTITY` if you have more than one.
2. Run `rustup target add x86_64-unknown-linux-musl` and `gh auth login`.
3. Run `git config core.hooksPath .githooks` to check every push for private details.
4. Let the release command notarize with an App Store Connect API key, in one of two ways:
   - Set `ASC_KEY_PATH`, `ASC_KEY_ID` and `ASC_ISSUER_ID`. Keep the key and any file that sets these outside the repository.
   - Save the key in your keychain with `xcrun notarytool store-credentials spo2`.

## Release

1. On a branch, set the version. This changes all four crates and their lock files.

   ```sh
   cargo run --manifest-path bundle/Cargo.toml -- version 0.3.0
   ```

2. Merge that branch into `main`.
3. If you keep the notary settings in a file, load them into this shell. `set -a` passes them on to the release command.

   ```sh
   set -a; . /path/to/notary-settings.env; set +a
   ```

4. Draft the release from the merged commit.

   ```sh
   git fetch origin && git switch --detach origin/main
   cargo run --manifest-path bundle/Cargo.toml -- release
   ```

   The command checks the version, the commit and the notary login first. Then it runs the tests, builds the Linux program and the Mac app, checks both for private details, notarizes the app and uploads a draft that only the repository's writers can see.
5. Download the draft to a folder outside the repository.

   ```sh
   gh release download v0.3.0 --dir ~/Downloads/spo2-0.3.0
   ```

6. Test the downloaded files, not your own build. Install the previous release in a macOS virtual machine, turn on history, and replace the app with the new one. Check that:
   - macOS opens the app without a warning.
   - The settings, the servers and the history are still there.
   - The window and the popover open in every theme.
   - A server that you add over SSH shows live readings in the popover and the window.
   - On an x86-64 Linux computer, `chmod +x spo2-linux-x86_64 && ./spo2-linux-x86_64 now` prints readings.
7. Write the notes. The draft lists the titles of the merged pull requests. Above them, say in a few plain sentences what is new and what changes for people who update.

   ```sh
   gh release view v0.3.0 --json body --jq .body > ~/Downloads/spo2-0.3.0/notes.md
   # Edit notes.md, then:
   bundle/leaks.sh files ~/Downloads/spo2-0.3.0/notes.md
   gh release edit v0.3.0 --notes-file ~/Downloads/spo2-0.3.0/notes.md
   ```

8. Publish the release.

   ```sh
   gh release edit v0.3.0 --draft=false
   ```

If something is wrong with a draft, delete it with `gh release delete v0.3.0`, fix `main` and start again from step 3. Once a release is public, leave it as it is and release a new version.

## Put the iPhone app on TestFlight

1. Once, run `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`, install an `Apple Distribution` certificate and download App Store provisioning profiles for `com.sandwichlegend.spo2`, `com.sandwichlegend.spo2.widgets` and `com.sandwichlegend.spo2.alerts`. Keep the profiles outside the repository. The app's own ID and profile need the Push Notifications capability.
2. Try the app in the simulator first. This builds `dist/ios/Payload/SpO2.app`:

   ```sh
   cargo run --manifest-path bundle/Cargo.toml -- ios --sim
   ```

   A widget that stays grey, or a button on one that does nothing, may be the simulator's fault. They need its `com.apple.linkd` and `com.apple.siriactionsd` services, which some tools turn off to save memory.

3. Build `dist/SpO2.ipa` and upload it, with the App Store Connect key from above. Each build gets the time as its build number.

   ```sh
   export IOS_PROFILE=/path/to/spo2.mobileprovision IOS_WIDGETS_PROFILE=/path/to/spo2-widgets.mobileprovision IOS_ALERTS_PROFILE=/path/to/spo2-alerts.mobileprovision
   cargo run --manifest-path bundle/Cargo.toml -- ios
   xcrun altool --upload-app -f dist/SpO2.ipa -t ios --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID" --p8-file-path "$ASC_KEY_PATH"
   ```

4. Testers get the build once Apple has processed it. `ios/Info.plist` declares the app's encryption exempt. Look at that again before an App Store release, or if the encryption changes.

## Deploy the relay

`relay/` is a Cloudflare Worker that passes readings on to Live Activities, and alerts to iPhones. Deploy it again only when it changes.

1. Once, create an Apple Push Notifications key for production in Apple's developer portal, limited to the topic `com.sandwichlegend.spo2`. Keep it outside the repository. Then, in `relay`:

   ```sh
   npm ci && npx wrangler login
   npx wrangler secret put APNS_KEY < /path/to/AuthKey.p8
   npx wrangler secret put APNS_KEY_ID
   npx wrangler secret put APNS_TEAM_ID
   ```

2. Test and deploy it:

   ```sh
   npm test && npx wrangler deploy
   ```

3. Send it a made-up token. `BadDeviceToken` means that Apple took the key:

   ```sh
   curl --json "{\"token\":\"$(printf 'ab%.0s' $(seq 32))\",\"sealed\":\"00\"}" https://relay.spo2.dev
   ```

The address is in `engine/src/push.rs`. Every installed `spo2` uses it, so keep it working.

## Keep private details out

Everything on GitHub is public: commits, branches, pull requests, issues and downloads. A deleted branch can still be found by its commit.

`bundle/leaks.sh` looks for your home folder, your computer's name, the email address in your global Git settings, private keys and GitHub tokens. The push hook runs it on commits that GitHub doesn't have yet, and the release command runs it on the finished programs. GitHub also blocks pushes with tokens that it recognizes.

The check can't see these, so look yourself:

- **Pictures.** Take them with `--snap`, which draws made-up readings. Never use a picture of your own desktop or servers.
- **Pull requests, issues and comments.** Leave out paths in your home folder, server names and addresses, and names of other projects.
- **Test data.** Use made-up servers, and addresses such as `192.168.1.5`.
