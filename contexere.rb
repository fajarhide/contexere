class Contexere < Formula
  desc "The context layer for AI coding agents: less noise, fewer tokens, nothing lost"
  homepage "https://github.com/fajarhide/contexere"
  version "0.9.5"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "188647fe5d5f082be8728d0587ebae0704f839752ed14d4c7dd53ca2aa0c9501"

      # The desktop app moves with the CLI on every upgrade (#1284). A resource does not
      # see the formula's version, so the release script writes it into this url.
      resource "desktop" do
        url "https://github.com/fajarhide/contexere/releases/download/v0.9.5/contexere-desktop-v0.9.5-aarch64-apple-darwin.app.tar.gz"
        sha256 "4313e8bc3d03ccd2ecc18183a61f77b5d7c33341c9886c540ef1ad3b92eaeed8"
      end
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "61834d95c73dc55219e130d082bfed101ccb86efc04388af1691d1cbdc7e716f"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-unknown-linux-musl.tar.gz"
      sha256 "1c2eb31d4edbb2fa035bd8ee9d305c41cb44ad78661ef2b6a4ddab33b25a010b"
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-unknown-linux-musl.tar.gz"
      sha256 "ca91fcffe95e96a770086635fe5540d184714c21bf6d7d7fa03a598462915d5f"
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
