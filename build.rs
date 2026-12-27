fn main() {
    // Gives the .exe its icon and its name in Explorer, the taskbar and Task Manager.
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Video Converter")
        .set("FileDescription", "Video Converter")
        .compile()
        .unwrap();
}
