# Blood Studio desktop

Run from the workspace root using Blood 0.0.22:

```sh
mkdir -p target
blood build app.main -o target/blood-studio
target/blood-studio --library /path/to/library
```

Pass a project folder directly to open it. `BLOOD_STUDIO_LIBRARY` overrides the default library directory; `CUE_LIBRARY` is also accepted.

On Linux, use Clang 19+, a Vulkan driver, wgpu-native v29 and development packages for Wayland, XCB, xkbcommon, Fontconfig, FreeType and HarfBuzz. Install the wgpu-native release's `include/webgpu/*.h` and `lib/libwgpu_native.so` under `/usr/local/include/webgpu` and `/usr/local/lib` respectively, and refresh the library cache with `ldconfig`. Set `export BLOOD_CC="$PWD/blood/app/linux-cc"` before building or testing. This links the UI libraries explicitly instead of relying on ELF assembly directives in Blood's native UI package.
