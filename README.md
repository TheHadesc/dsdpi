# DSDPİ

DSDPİ, Windows 10 ve 11 x64 için Rust ile yazılmış bir GoodbyeDPI bağlantı yöneticisidir.

## Kurulum ve kullanım

1. [Sürümler](https://github.com/TheHadesc/dsdpi/releases) sayfasından `dsdpi-0.1.0-windows-x64-setup.exe` dosyasını indirip çalıştırın.
2. Başlat menüsünden **DSDPİ**’yi açın ve WinDivert sürücüsünü yüklemek için gereken Windows yönetici onayını verin.
3. **Bağlantıyı başlat** düğmesine tıklayın. Uygulama, GoodbyeDPI 0.2.2’nin genel ülke ayarını (`-5`) Türkiye profili olarak kullanır.
4. Pencereyi kapattığınızda uygulama sistem tepsisinde çalışmaya devam eder. Tepsi simgesine sağ tıklayarak bağlantıyı durdurabilir veya uygulamadan çıkabilirsiniz.

**Windows açılışında başlat** seçeneği varsayılan olarak kapalıdır. Açtığınızda DSDPİ, seçeneği etkinleştiren yönetici hesabı oturum açınca tepside başlar ve Türkiye profilini etkinleştirir. Başlangıç ayarı için Windows Görev Zamanlayıcı kullanılır.

Kurulum Windows’un **Yüklü uygulamalar** ekranından kaldırılabilir. Güncelleme veya kaldırma öncesinde tepsi menüsünden **Çıkış**’ı seçin.

## Kurulum paketini derleme

Linux üzerinde Rust 1.85 veya üzeri, LLVM-MinGW (UCRT), NSIS, curl ve unzip gerekir. LLVM-MinGW ve NSIS komutlarını PATH’e ekleyin.

```sh
rustup target add x86_64-pc-windows-gnullvm
./installer/build.sh
```

Derleme betiği yayımlanan GoodbyeDPI arşivini indirir, sabit SHA-256 değeriyle doğrular ve motoru, sürücüyü ve lisansları `dist/dsdpi-0.1.0-windows-x64-setup.exe` paketine ekler. `DSDPI_LINKER`, `DSDPI_WINDRES` ve `DSDPI_MAKENSIS` ortam değişkenleriyle ilgili araçların yolu ayarlanabilir.

Windows üzerinde test ederken bağlantıyı başlatma ve durdurmayı, pencereyi tepsiye kapatıp yeniden açmayı, oturum açılışında başlatmayı ve kaldırmayı kontrol edin. Kurulum ve uygulama bu sürümde imzasızdır.

## Lisans

DSDPİ kaynak kodu [MIT lisansı](LICENSE) ile yayımlanır. Kurulum paketindeki üçüncü taraf bileşenlerin kendi lisansları geçerlidir. [Üçüncü taraf bileşenler](installer/THIRD-PARTY.txt)
