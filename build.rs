// Windows 실행 파일에 아이콘과 버전 정보를 넣는다 (탐색기·작업 표시줄·바로가기에 보이는 그림).
// 리소스 도구가 없는 환경(다른 OS 에서 Windows 용을 검사할 때 등)에서는 건너뛰고 경고만 남긴다.
fn main() {
    println!("cargo:rerun-if-changed=ndir.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("ndir.ico")
            .set("ProductName", "N-dir")
            .set("FileDescription", "N-dir 파일 탐색기")
            .set("LegalCopyright", "N-dir")
            // Windows 10/11 용 프로그램이라는 표식. 없으면 Windows 가 옛 버전용으로 취급해 일부 기능을 꺼 둔다
            // 공용 컨트롤 6 선언: 설치·확인 창의 단추가 지금 Windows 모양으로 나오게
            .set_manifest(MANIFEST);
        if let Err(e) = res.compile() {
            println!("cargo:warning=아이콘을 넣지 못함: {e}");
        }
    }
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="N-dir" version="1.0.0.0"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;
