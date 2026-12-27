# DSDPİ

DSDPİ, Windows 10 ve 11 x64 için Rust ile yazılmış bir GoodbyeDPI ve Zapret 2 bağlantı yöneticisidir. Arayüz [GPUI](https://gpui.rs/) 0.3.0 ve Windows'un DirectX 11 grafik altyapısını kullanır.

## Kurulum ve kullanım

1. [Sürümler](https://github.com/TheHadesc/dsdpi/releases) sayfasından `dsdpi-0.3.10-windows-x64-setup.exe` dosyasını indirip çalıştırın.
2. Başlat menüsünden **DSDPİ**’yi açın ve WinDivert sürücüsünü yüklemek için gereken Windows yönetici onayını verin.
3. **GoodbyeDPI** veya **Zapret 2** sekmesini ve bağlantı profilini seçip **Bağlantıyı başlat** düğmesine tıklayın. Her internet sağlayıcısında etkinlik değişebilir.
4. Küçültme ve kapatma düğmeleri uygulamayı sistem tepsisine alır ve bağlantıyı etkin bırakır. Tepsi simgesinden pencereyi tekrar açabilirsiniz. Tepsi menüsündeki **Çıkış** bağlantıyı durdurur ve uygulamayı kapatır.

İki motor aynı anda çalışmaz. Diğer sekmeye geçtiğinizde **Bu motora geç** düğmesi etkin motorun tüm işlemleri sonlanınca seçili motoru başlatır. Durdurma başarısız olursa hata gösterilir ve diğer motor başlatılmaz. Windows oturumu kapandığında da motor işlemleri sonlandırılır.

## Bağlantı profilleri

| Profil | GoodbyeDPI 0.2.3rc3 | Zapret 2 v1.0.9 |
| --- | --- | --- |
| Kapsamlı | `-9` (QUIC engelleme ve iki sahte paket yöntemi) | HTTP, HTTPS ve QUIC |
| Dengeli | `-8` (QUIC engellemesi olmadan) | HTTP ve HTTPS |
| Hafif | `-6` (tek sahte paket yöntemi) | TCP üzerinden HTTPS |

Seçilen profil **Bu profile geç** düğmesiyle uygulanır. Mevcut motor tamamen durdurulduktan sonra yeni profil başlar. Windows başlangıç seçeneği etkinleştirildiğinde seçili motor ve profil kaydedilir.

HTTPS adresini profil seçeneklerinin altındaki alana girin ve **Uygun profili bul** düğmesine basın. DSDPİ önce motorsuz erişimi kontrol eder. Ardından gerektiğinde Hafif, Dengeli ve Kapsamlı profilleri sırayla dener. İki başarılı HTTPS yanıtı veren ilk profili önerir. Test geçici bağlantı kesintisine yol açabilir. Test tamamlandığında veya iptal edildiğinde önceki motor ve profil geri yüklenir. **Profili seç** öneriyi seçer. Bağlantı düğmesi seçili profili uygular. Sonuç test edilen adres ve HTTPS üzerinden TCP erişimi için geçerlidir.

## Windows ayarları ve bağlantı

**Windows DNS** satırı Cloudflare DoH’u elle açar veya kapatır. GoodbyeDPI ve Zapret 2 başlatıldığında (tepsi, oturum açılışı ve profil testi dahil) DoH otomatik olarak denenir. Otomatik oturum motorla birlikte kapanır. Önceden elle açtığınız oturum, kapatana veya DSDPİ’den çıkana kadar sürer. X ile tepsiye küçültmek oturumu sonlandırmaz.

Windows’un yerleşik DoH desteği, yönetici izni ve tek bir fiziksel varsayılan ağ bağlantısı gerekir. DSDPİ önce Cloudflare’a HTTPS üzerinden ulaşmayı dener. Etkin bağdaştırıcının DNS ayarlarını ve Cloudflare şifreleme kurallarını yedekler. Sistem DNS’ini kullanan uygulamalar bu değişiklikten etkilenir. Özel DNS kullanan tarayıcılar kendi ayarlarını izleyebilir. DoH kurulamazsa motor çalışabilir ve DNS satırında uyarı görünür.

Yardımcı işlem normal çıkışta veya uygulama bağlantısını kaybettiğinde yedeği geri yükler. Kesinti yüzünden yarım kalan geri yükleme bir sonraki açılışta yeniden denenir. Ağ bağdaştırıcısı kaldırılmışsa tekrar bağlayıp geri yüklemeyi yeniden deneyin.

DSDPİ proxy, güvenlik duvarı ve hosts dosyası ayarlarını değiştirmez. Motorlar kendi klasörlerindeki dosyaları kullanır. GoodbyeDPI profillerinde DNS yönlendirme seçenekleri bulunmaz. Zapret 2’nin WinDivert filtreleri yerel ağ ve geri döngü trafiğini hariç tutar.

WinDivert, motor çalışırken ağ paketlerini işler. Motor işlemleri sonlanınca DSDPİ'nin kullandığı paket filtreleri kapanır. Paylaşılan WinDivert sürücüsü Windows'ta yeniden başlatmaya kadar yüklü kalabilir. Uygulama başka WinDivert kullanıcılarının sürücüsünü, hizmetini veya ağ ayarlarını silmez. [WinDivert belgeleri](https://reqrypt.org/windivert-doc.html#uninstalling)

**Windows açılışında başlat** seçeneği varsayılan olarak kapalıdır. Açtığınızda DSDPİ, seçeneği etkinleştiren yönetici hesabı oturum açınca tepside başlar ve o sekmedeki motoru çalıştırır. Başlangıç ayarı için Windows Görev Zamanlayıcı kullanılır.

Kurulum Windows’un **Yüklü uygulamalar** ekranından kaldırılabilir. Güncelleme veya kaldırma öncesinde tepsi menüsünden **Çıkış**’ı seçin.

## Otomatik güncelleme

DSDPİ açılışta GitHub Releases üzerinden en yeni kararlı sürümü arka planda kontrol eder. Yeni sürüm bulunduğunda **İndir ve kur** düğmesi görünür. Uygulama kurulum paketinin boyutunu ve GitHub tarafından sağlanan SHA-256 özetini doğrular, etkin motoru güvenli şekilde durdurur ve normal kurulum sihirbazını açar. İnternet erişimi veya dosya doğrulaması başarısız olursa mevcut sürüm kullanılmaya devam eder. Güncellemeler imzasız kurulum paketleri olduğu için yalnızca resmi DSDPİ GitHub deposundan indirilir.

## Kurulum paketini derleme

Windows üzerinde güncel kararlı Rust MSVC x64 araç zinciri, Visual Studio C++ Build Tools, Windows SDK (FXC gölgelendirici derleyicisi dahil), NSIS ve Python 3 gerekir.

```powershell
rustup target add x86_64-pc-windows-msvc
.\installer\build.ps1
```

Linux üzerinden Windows paketi derlemek için güncel kararlı Rust, LLVM-MinGW (UCRT), NSIS, curl, unzip ve Python 3 gerekir. GPUI'nin DirectX 11 gölgelendiricilerini Windows'taki GPUI 0.3.0 derlemesinin `gpui_renderer_d3d11` çıktı klasöründen alın ve `GPUI_SHADERS_DIR` ortam değişkenini bu klasöre yönlendirin. LLVM-MinGW ve NSIS komutlarını PATH’e ekleyin.

```sh
rustup target add x86_64-pc-windows-gnullvm
./installer/build.sh
```

Derleme betikleri resmi GoodbyeDPI ve Zapret 2 arşivlerini indirir, sabit SHA-256 değerleriyle doğrular ve iki motoru, sürücüleri, Lua betiklerini ve lisansları `dist/dsdpi-0.3.10-windows-x64-setup.exe` paketine ekler. Linux betiğinde `DSDPI_LINKER`, `DSDPI_WINDRES` ve `DSDPI_MAKENSIS` ortam değişkenleriyle araç yolları ayarlanabilir.

Windows üzerinde `cargo test --locked` komutu, ağ trafiğine müdahale etmeden örnek alt işlemlerle motor sahipliği ve kapanışını test eder. Gerçek bağlantı testlerinde başlatma, durdurma, küçültüp tepsiden yeniden açma, pencereyi kapatma, oturum açılışında başlatma ve kaldırma akışlarını kontrol edin. Kurulum ve uygulama bu sürümde imzasızdır.

## Lisans

DSDPİ kaynak kodu [MIT lisansı](LICENSE) ile yayımlanır. Kurulum paketindeki üçüncü taraf bileşenlerin kendi lisansları geçerlidir. [Üçüncü taraf bileşenler](installer/THIRD-PARTY.txt)
