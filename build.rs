// Windows 실행 파일에 아이콘과 버전 정보를 넣는다 (탐색기·작업 표시줄·바로가기에 보이는 그림).
// 리소스 도구가 없는 환경(다른 OS 에서 Windows 용을 검사할 때 등)에서는 건너뛰고 경고만 남긴다.
fn main() {
    println!("cargo:rerun-if-changed=ndir.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("ndir.ico")
            .set("ProductName", "N-dir")
            .set("FileDescription", "N-dir 파일 탐색기")
            .set("LegalCopyright", "N-dir");
        if let Err(e) = res.compile() {
            println!("cargo:warning=아이콘을 넣지 못함: {e}");
        }
    }
}
