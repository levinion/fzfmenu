class Fzfmenu < Formula
  desc "An application launcher based on fzf"
  homepage "https://github.com/levinion/fzfmenu"
  version "0.6.1"
  license "GPL-3.0-only"

  on_macos do
    on_arm do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.1/fzfmenu-0.6.1-macos-arm64.tar.gz"
      sha256 "5ad0da424dc85b3728e34410e95396f63ea29d02bfbb1c18356e0f47772bf73c"
    end

    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.1/fzfmenu-0.6.1-macos-x86_64.tar.gz"
      sha256 "1a6c737b825d033275f97fd9eef4f8e4589d456f272e97b0d4b3658d9c17331c"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.1/fzfmenu-0.6.1-linux-x86_64.tar.gz"
      sha256 "e20aae1fc2e2f5832368191769cf8920fd496e93ac78348862df405aadd27f84"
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
