# The Homebrew formula for the weavon/homebrew-tap repository.
# packaging/update_manifests.py writes the version and the SHA-256 values of a release.
class Weavon < Formula
  desc "Convert documents between formats, compatible with Pandoc 3.14"
  homepage "https://weavon.org/"
  version "0.3.1"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.1/weavon-v0.3.1-aarch64-apple-darwin.tar.gz"
      sha256 "ff06b0c17c39e03f6f21f310fca0bd9b12ad2398bc0a3d42a90e56f87545b509"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.1/weavon-v0.3.1-x86_64-apple-darwin.tar.gz"
      sha256 "3055406ce4f66ff8f56af74f869391634438efdeea01f2a6aab8164b2c4ba4af"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.1/weavon-v0.3.1-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "7104322b87b79f492a3fc16bef8c2ebb1e57dfe3acc389c13b244eb2d8d872c6"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.1/weavon-v0.3.1-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "737de0503131d3741b324823d593f6bfe07a8b92a99a1b6a376ef54831aaba6e"
    end
  end

  def install
    bin.install "weavon"
    generate_completions_from_executable(bin/"weavon", "completions")
    doc.install "README.md", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.html", "third_party"
  end

  def caveats
    <<~EOS
      Weavon runs in Pandoc 3.14 mode when you start it with the name pandoc.
      Turn on drop-in mode by running
        weavon setup pandoc
      Remove the pandoc link later by running
        weavon setup pandoc --undo
    EOS
  end

  test do
    assert_match "weavon #{version}", shell_output("#{bin}/weavon --version")
    (testpath/"hello.md").write "# Hello\n\nSome *text*.\n"
    system bin/"weavon", "hello.md", "-o", "hello.html"
    html = (testpath/"hello.html").read
    assert_match '<h1 id="hello">Hello</h1>', html
    assert_match "<em>text</em>", html
  end
end
