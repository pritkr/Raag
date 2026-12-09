# SPDX-License-Identifier: GPL-3.0-or-later
cask "raag" do
  version "0.1.0-beta.1"
  sha256 :no_check # Replace with release SHA-256 from Raag-<version>-macos-universal.dmg

  url "https://github.com/resonance-ytmusic/resonance/releases/download/v#{version}/Raag-#{version}-macos-universal.dmg"
  name "Raag"
  desc "Pure-Rust YouTube Music client with offline downloads, DSP, AirPlay 2, and Listen Together"
  homepage "https://github.com/resonance-ytmusic/resonance"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :ventura"

  app "Raag.app"

  zap trash: [
    "~/Library/Application Support/dev.resonance.ytmusic",
    "~/Library/Caches/dev.resonance.ytmusic",
    "~/Library/Preferences/dev.resonance.ytmusic.plist",
  ]
end
