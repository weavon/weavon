# Source-build formula template for upstream homebrew-core submission.
# Update `url` and `sha256` with the tagged source tarball checksum after release.
class Weavon < Formula
  desc "Convert documents between formats, compatible with Pandoc 3.15"
  homepage "https://weavon.org/"
  url "https://github.com/weavon/weavon/archive/refs/tags/v0.3.2.tar.gz"
  sha256 "d3eec6c49d6f8d04fdffb032c20537b8307f8208cec0c0fa5926d18ca5e72486"
  license any_of: ["MIT", "Apache-2.0"]
  head "https://github.com/weavon/weavon.git", branch: "main"

  depends_on "rust" => :build

  def install
    system "cargo", "install", "--profile", "dist", *std_cargo_args(path: "crates/weavon-cli")
    generate_completions_from_executable(bin/"weavon", "completions")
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
