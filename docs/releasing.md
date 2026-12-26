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

1. On a branch, set the version. This changes all three crates and their lock files.

   ```sh
   cargo run --manifest-path bundle/Cargo.toml -- version 0.3.0
   ```

2. Merge that branch into `main`.
3. Draft the release from the merged commit.

   ```sh
   git fetch origin && git switch --detach origin/main
   cargo run --manifest-path bundle/Cargo.toml -- release
   ```

   The command checks the version, the commit and the notary login first. Then it runs the tests, builds the Linux program and the Mac app, checks both for private details, notarizes the app and uploads a draft that only the repository's writers can see.
4. Download the draft with `gh release download v0.3.0` and try it. Use a virtual machine that has the previous version, so that you test the update too.
5. Read the draft's notes. They list the titles of the merged pull requests.
6. Publish it.

   ```sh
   gh release edit v0.3.0 --draft=false
   ```

If something is wrong with a draft, delete it with `gh release delete v0.3.0`, fix `main` and start again from step 3. Once a release is public, leave it as it is and release a new version.

## Keep private details out

Everything on GitHub is public: commits, branches, pull requests, issues and downloads. A deleted branch can still be found by its commit.

`bundle/leaks.sh` looks for your home folder, your computer's name, the email address in your global Git settings, private keys and GitHub tokens. The push hook runs it on commits that GitHub doesn't have yet, and the release command runs it on the finished programs. GitHub also blocks pushes with tokens that it recognizes.

The check can't see these, so look yourself:

- **Pictures.** Take them with `--snap`, which draws made-up readings. Never use a picture of your own desktop or servers.
- **Pull requests, issues and comments.** Leave out paths in your home folder, server names and addresses, and names of other projects.
- **Test data.** Use made-up servers, and addresses such as `192.168.1.5`.
