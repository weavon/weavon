# The Homebrew formula for the weavon/homebrew-tap repository.
# packaging/update_manifests.py writes the version and the SHA-256 values of a release.
class Weavon < Formula
  desc "Convert documents between formats, compatible with Pandoc 3.15"
  homepage "https://weavon.org/"
  version "0.3.3"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.3/weavon-v0.3.3-aarch64-apple-darwin.tar.gz"
      sha256 "6748e61fdd8c739bdfa0cffcebeb3003081f2dcfef4c57051af4bfc7c617763a"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.3/weavon-v0.3.3-x86_64-apple-darwin.tar.gz"
      sha256 "1f468f952b8dedf6982ccde639fa4be67ac0ef27315ecde6763c39b1e4ddb207"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.3/weavon-v0.3.3-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "de0d226b56fcbcefd501b77a0b90f17198a1f4fc68900e06d9767afec420eaff"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.3/weavon-v0.3.3-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "01a6ea8d04415f6fe43eb0be061e0eb9e5640bfcd48a2b72b67d6ec1a7a7764a"
    end
  end

  def install
    bin.install "weavon"
    generate_completions_from_executable(bin/"weavon", "completions")
    doc.install "README.md", "THIRD_PARTY_NOTICES.md", "THIRD_PARTY_LICENSES.html", "third_party"
  end

  def caveats
    <<~EOS
      Weavon runs in Pandoc 3.15 mode when you start it with the name pandoc.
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
