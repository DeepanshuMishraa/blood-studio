# Web capture and OCR

`webcapture.webshot` renders an HTTP(S) URL to a PNG and returns its pixel width and height. It uses a new temporary Chromium profile with the browser sandbox enabled, a loopback DevTools connection, and a device scale factor of 1. It does not reuse browser sign-ins. Scroll mode walks the document to load lazy content, then captures it in one frame up to 15,000 pixels high. Chat and consent-banner removal matches common selectors; it does not click consent buttons.

`webcapture.ocr` reads a local PNG, JPEG, BMP or TIFF screenshot and sends the image bytes to Tesseract over stdin. It returns trimmed UTF-8 text, including an empty string when no text was recognized.

Both functions require `std.sys.Host` and report `webcapture.CaptureError { message }`. No extra Blood packages are needed.

## Runtime tools

- Install current Chrome, Chromium or Edge. Set `BLOOD_CHROMIUM` to override executable discovery.
- Install Tesseract with English language data. `BLOOD_TESSERACT` overrides its executable; `BLOOD_OCR_LANG` selects installed language codes such as `eng+fra`.
- The executable overrides are paths or binary names, not shell commands. By default, the package searches `PATH` and common macOS and Windows install locations.

## Verification

From the workspace root, run `BLOOD_NO_VERDICT_CACHE=1 blood test blood/webcapture --release --engine native --timeout 160`. The `integration` test requires both runtime tools and English OCR data. It serves an isolated page on an ephemeral IPv4 loopback port, checks the rendered text with Tesseract, and verifies that a failed navigation preserves an existing file. Use `--skip-tag integration` for only the tool-independent checks.
