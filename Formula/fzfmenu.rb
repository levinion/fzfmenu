class Fzfmenu < Formula
  desc "An application launcher based on fzf"
  homepage "https://github.com/levinion/fzfmenu"
  version "0.5.0"
  license "GPL-3.0-only"

  on_macos do
    on_arm do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.5.0/fzfmenu-0.5.0-macos-arm64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end

    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.5.0/fzfmenu-0.5.0-macos-x86_64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.5.0/fzfmenu-0.5.0-linux-x86_64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  depends_on "fzf"

  def install
    bin.install "fzfmenu"
  end

  test do
    assert_match "fzfmenu #{version}", shell_output("#{bin}/fzfmenu --version")
  end
end
