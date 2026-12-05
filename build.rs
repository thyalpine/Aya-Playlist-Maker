fn main() {
    // Only does anything when building on Windows: puts the icon into the .exe
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.compile().expect("could not add the icon to the Windows program");
    }
}
