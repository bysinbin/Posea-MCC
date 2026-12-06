# Posea Monitor Control Center (Posea MCC)

LG monitörler için **Rust + Tauri v2** ile geliştirilmiş, **LG OnScreen Control** benzeri yerel Windows donanım ve pencere kontrol yazılımı.

## Özellikler

- **Donanım DDC/CI Kontrolü (`dxva2.dll`)**
  - **Resim Modları (`VCP 0x15`):** Custom, Reader, Cinema, Standard, HDR Effect, Vivid, FPS, RTS, Color Weakness (+ `⚙` Ayarlar altında canlı VCP kalibrasyonu ve tek tıkla `Safe Reset`)
  - **Temel Ayarlar:** Parlaklık (`0x10`), Kontrast (`0x12`), Ekran Yönü (`0° / 90° / 180° / 270°` — 15 sn güvenli geri almalı Win32 `ChangeDisplaySettingsExW`)
  - **Oyun Ayarları:** Response Time (`0xF7`), onay korumalı Adaptive-Sync / VRR (`0xF8`), Black Stabilizer (`0xF9`)
  - **Ekstra DDC & Güvenli GPU LUT:**
    - Hoparlör Sesi (`0x62`), Sessiz (`0x8D`), Aspect Ratio (`0xF5`), Smart Energy Saving (`0xF6`)
    - Onay korumalı Giriş Kaynağı (`0x60`) ve Monitör Uyku Modu (`0xD6`)
    - LG firmware uyumsuzluğu olmadan 60fps çalışan **GPU LUT R / G / B Dengesi & Renk Sıcaklığı Profilleri** (`6500K`, `5500K`, `4800K`, `7500K`, `9300K`)
    - Üst çubukta salt okunur canlı **Windows HDR (`HDR ON`)** uyarısı
- **Screen Split & PIP (17 Düzen)**
  - Full screen, 2 / 3 / 4 / 6 / 8 ekran bölmeleri ve 4 köşe PIP (`HWND_TOPMOST`)
  - Windows 10/11 görünmez DWM kenarlık telafisi (`DWMWA_EXTENDED_FRAME_BOUNDS`) ile boşluksuz hizalama
  - **Canlı Sürükle-Bırak (`GetGUIThreadInfo`):** Aktif split düzeninde herhangi bir pencereyi başlığından sürüklediğinizde tıklama geçiren (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT`) neon bölge rehberi açılır ve bıraktığınız alana oturur
  - **Application Position:** Uygulamaları belirli monitör + düzen + bölgeye kaydetme ve Windows başlangıcında otomatik yerleştirme
- **5:9 Ultrawide Modu**
  - 21:9 monitörün sağ `5:9` şeridinde `1080×640` `CatmullRom` + kayıpsız hızlı PNG önizlemeli canlı pencere dock'u
  - Küçültülen uygulamalar için **son önizleme önbelleği** + gerçek pencere ikonu (`WM_GETICON` / `GCLP_HICON`) desteği
  - Karta tıkladığınızda pencereyi geri yükleyip sol `16:9` çalışma alanına hizalar
- **Sistem Tepsisi & Tek Örnek Koruması**
  - Monitör Seçimi, Ekran Yönü, Screen Split, 5:9 Modu ve Windows başlangıcında simge durumunda başlatma (`--minimized`)
  - Win32 `CreateMutexW` tek-örnek koruması (ikinci kez açıldığında mevcut pencereyi öne getirir)

## Derleme ve Çalıştırma

### Gereksinimler
- Windows 10 / 11 (Microsoft Edge WebView2 Runtime — Windows 11'de yerleşik)
- Rust (`rustc` & `cargo`)

```powershell
# Testleri çalıştır (DDC/CI salt okunur prob + güvenlik doğrulaması + split geometrisi)
cargo test

# Geliştirme çalıştırması
cargo run

# Optimize edilmiş tek .exe derlemesi (~4.1 MB)
cargo build --release
```

Derleme çıktısı: `target\release\posea-monitor-control-center.exe`

## Lisans

Bu proje [LICENSE](LICENSE) dosyasında belirtilen lisans koşullarına tabidir.
