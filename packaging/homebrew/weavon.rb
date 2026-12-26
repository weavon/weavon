# The Homebrew formula for the weavon/homebrew-tap repository.
# packaging/update_manifests.py writes the version and the SHA-256 values of a release.
class Weavon < Formula
  desc "Convert documents between formats, compatible with Pandoc 3.15"
  homepage "https://weavon.org/"
  version "0.3.2"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.2/weavon-v0.3.2-aarch64-apple-darwin.tar.gz"
      sha256 "17165ec79c0a1af85f15673a01d5303f0ed7dfdf8464b162e012b5106c00167c"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.2/weavon-v0.3.2-x86_64-apple-darwin.tar.gz"
      sha256 "6c5f30e6b4876e2d95c1d24f81c0089b9d7d9d78d50407a5610cd74143d40169"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/weavon/weavon/releases/download/v0.3.2/weavon-v0.3.2-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "6d798cc2793da64becfea83db407d26dc96d3be8cc183cbe0f687f245d85a8da"
    end
    on_intel do
      url "https://github.com/weavon/weavon/releases/download/v0.3.2/weavon-v0.3.2-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "848363283791c439af92ecd895d13e401e6d53badca9bec8fd862354977c728b"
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
