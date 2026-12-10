class Contexere < Formula
  desc "The context layer for AI coding agents: less noise, fewer tokens, nothing lost"
  homepage "https://github.com/fajarhide/contexere"
  version "0.9.3"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "bf5f2d83d6ef20767b0045e8fde578ea4bea5bd00eba187f200ba8b31972b235"
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "1e69ed73797fc233fea41ac24ee0c38e9b1db7e70eabf7daf7e44e3fd8be7257"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-aarch64-unknown-linux-musl.tar.gz"
      sha256 "90e783e7d9fb43fdafcd0c46519f1a0c4bf5a7d2180760335559cb6121c4fa3e"
    end
    on_intel do
      url "https://github.com/fajarhide/contexere/releases/download/v#{version}/contexere-v#{version}-x86_64-unknown-linux-musl.tar.gz"
      sha256 "472071227ebbaad0705b0e448afe0a82909c8dba6d116c2bd8213b70cedf8dbe"
    end
  end

  def install
    bin.install "contexere"
  end

  def caveats
    <<~EOS
      Quick start:
        contexere init         # pick your agents (interactive)
        contexere doctor       # check the hooks fire and redact
        contexere stats        # what it saved on your own history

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
