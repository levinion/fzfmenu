class Fzfmenu < Formula
  desc "An application launcher based on fzf"
  homepage "https://github.com/levinion/fzfmenu"
  version "0.6.0"
  license "GPL-3.0-only"

  on_macos do
    on_arm do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.0/fzfmenu-0.6.0-macos-arm64.tar.gz"
      sha256 "13b1503ba37e79d0c09cf886b50b17792dc2b8aba86a45373197ff9b616d05cf"
    end

    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.0/fzfmenu-0.6.0-macos-x86_64.tar.gz"
      sha256 "9b4a6ea6640d7be287c0655df992fb635e31b7b30ab30a0e931909e169c75e2c"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/levinion/fzfmenu/releases/download/v0.6.0/fzfmenu-0.6.0-linux-x86_64.tar.gz"
      sha256 "97dda155ecdba9f6ffb52c13322d73f90cd77b130002260007620c903a20a4b1"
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
