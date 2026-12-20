# Cask for a Homebrew tap (for example a repository named homebrew-sky).
cask "sky" do
  arch arm: "arm64", intel: "x64"

  version "{{VERSION}}"
  sha256 arm:   "{{SHA256:MACOS_ARM64_DMG}}",
         intel: "{{SHA256:MACOS_X64_DMG}}"

  url "{{DOWNLOAD_URL}}/Sky-#{version}-macos-#{arch}.dmg"
  name "Sky"
  desc "Compact, local-first desktop AI assistant"
  homepage "{{HOMEPAGE}}"

  # Sky updates itself from inside the app; `brew upgrade` leaves it alone.
  auto_updates true
  depends_on macos: ">= :catalina"

  app "Sky.app"

  zap trash: [
    "~/Library/Application Support/dev.sky.desktop",
    "~/Library/Caches/dev.sky.desktop",
    "~/Library/LaunchAgents/Sky.plist",
    "~/Library/Preferences/dev.sky.desktop.plist",
    "~/Library/Saved Application State/dev.sky.desktop.savedState",
    "~/Library/WebKit/dev.sky.desktop",
  ]
  # API keys are in the login keychain (service "dev.sky.desktop") and are not
  # removed by Homebrew; `Sky.app/Contents/MacOS/sky-desktop --purge-user-data --yes`
  # removes them together with the data above.
end
