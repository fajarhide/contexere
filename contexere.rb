class Contexere < Formula
  desc "The context layer for AI coding agents: less noise, fewer tokens, nothing lost"
  homepage "https://github.com/fajarhide/contexere"
  version "0.9.4"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "09dbcde79565341fa2a99efa8e0be65273b0fec3d7b4c512dd85215ae69c25ff"

      # The desktop app moves with the CLI on every upgrade (#1284). A resource does not
      # see the formula's version, so the release script writes it into this url.
      resource "desktop" do
        url "https://github.com/fajarhide/contexere/releases/download/v0.9.4/contexere-desktop-v0.9.4-aarch64-apple-darwin.app.tar.gz"
        sha256 "0000000000000000000000000000000000000000000000000000000000000000"
      end
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "62dae99e909fed0bd49814589db6f66e8c06597edccfcd894650af4b7a3fdc1d"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-unknown-linux-musl.tar.gz"
      sha256 "bdd519aedb4b9cf4ca12c8946c5932d34cef0bc6b7d33a123ff6b103f8ebc6e1"
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-unknown-linux-musl.tar.gz"
      sha256 "c5de7f8e485192f3909359ed9bc96a32e7b281aa6a11fd140d2ff8f2a6c9f805"
    end
  end

  def install
    bin.install "contexere"
    # Staging strips the archive's top folder, so the working dir is the app's inside.
    resource("desktop").stage { (prefix/"Contexere.app").install Dir["*"] } if OS.mac? && Hardware::CPU.arm?
  end

  def caveats
    <<~EOS
      Quick start:
        contexere init         # pick your agents (interactive)
        contexere doctor       # check the hooks fire and redact
        contexere stats        # what it saved on your own history
        contexere app          # open the desktop app (Apple silicon Macs)

      0.9.0 no longer installs `omni`. Hooks that still call it stop working:
      run `contexere init` again.
    EOS
  end

  test do
    assert_match "Contexere", shell_output("#{bin}/contexere version")
    assert_match "Signal Report", shell_output("#{bin}/contexere stats 2>&1", 0)
    assert_match "Contexere Doctor", shell_output("#{bin}/contexere doctor 2>&1", 0)
    refute_path_exists bin/"omni"
  end
end
