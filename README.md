<p align="center"><img src="docs/images/logo.jpg" alt="TR Radyo" width="220"></p>

<h1 align="center">TR Radyo</h1>

<h4 align="center">GTA VI'ın radyo çarkında Türk radyoları: canlı yayın, oyunun kendi sesinden</h4>

<p align="center">
  <a href="https://youtu.be/wh-Ll64VfUQ"><img src="docs/images/video.jpg" alt="TR Radyo oyunda: videoyu izle" width="560"></a><br>
  <a href="https://youtu.be/wh-Ll64VfUQ">▶ Oyunda nasıl göründüğünü izle (YouTube)</a>
</p>

<p align="center">
  <a href="#radyolar">Radyolar</a> •
  <a href="#kurulum">Kurulum</a> •
  <a href="#radyo-nasıl-değiştirilir">Radyo değiştirme</a> •
  <a href="#ayarlar">Ayarlar</a> •
  <a href="#sorun-çözme">Sorun çözme</a> •
  <a href="#derleme">Derleme</a>
</p>

Radyo çarkına **TR Radyo** adında bir istasyon eklenir. Seçince internetten canlı Türk radyosu çalar; arabanın
hoparlöründen, oyunun radyo ses ayarıyla, oyunun kendi radyolarıyla aynı ses seviyesinde. Çarkta radyonun adı, o an
çalan şarkı ve radyonun logosu görünür.

## Radyo nasıl değiştirilir

Çarktan **TR Radyo**'yu seç. Radyolar arasında geçmek için (TR Radyo çalarken):

| | Sonraki radyo | Önceki radyo |
| --- | --- | --- |
| 🎮 **Xbox kolu** | yön tuşu **sol ⬅** basılı tut + **B** | yön tuşu **sol ⬅** basılı tut + **X** |
| 🎮 **PlayStation kolu** (DualSense, DualShock 4) | yön tuşu **sol ⬅** basılı tut + **Daire ○** | yön tuşu **sol ⬅** basılı tut + **Kare □** |
| ⌨️ **PC (klavye)** | **Page Down** | **Page Up** |

* Klavyedeki medya tuşları da çalışır (sonraki / önceki parça).
* Tuşlar sadece TR Radyo çalarken ve oyun penceresi öndeyken çalışır.
* Klavye tuşlarını `tr_radio.toml`'dan değiştirebilirsin (bkz. [Ayarlar](#ayarlar)).
* Çarkta radyonun adı, çalan şarkı ve logosu değişir. Son dinlediğin radyo hatırlanır; TR Radyo'dan çıkınca yayın
  10 saniye açık kalır (geri dönersen hemen çalar), sonra kapanır.

## Özellikler

* **12 Türk radyosu hazır**, istediğini çıkar, istediğini ekle (`tr_radio.toml`).
* **Oyunun sesinden:** araba, kulaklık, evdeki radyo; uzaklık, ses ayarı, efektler oyunun kendisi gibi.
* **Ses seviyesi otomatik:** her radyo oyunun radyolarının seviyesine (-14 LUFS) getirilir, biri bağırıp öteki
  fısıldamaz.
* **Şarkı adı ve sanatçı** çarkta, radyonun yayınından canlı.
* **Radyo logoları** çarktaki istasyon simgesinde.
* **Kanal değiştirme** kumandayla ya da klavyeyle.
* **Kendi radyonu ekle:** adını yazman yeter, adresini ve logosunu [Radio Browser](https://www.radio-browser.info)'dan
  kendisi bulur.
* **Kopan bağlantıyı kendisi yeniden kurar.**
* **Tek dosya:** `tr_radio.asi`. Oyun dosyalarına dokunmaz, sadece oyun açıkken çalışır.

## Radyolar

| Radyo | Yayın |
| --- | --- |
| Virgin Radio Türkiye | MP3 128 kbit/s |
| Radyo 45'lik | AAC+ |
| Süper FM | AAC+ |
| Joy Türk | MP3 128 kbit/s |
| Metro FM | AAC+ |
| Power FM | MP3 |
| Radyo Fenomen | AAC 48 kHz |
| TRT FM | AAC |
| Alem FM | AAC |
| Show Radyo | AAC+ |
| Pal Station | AAC+ |
| Joy FM | AAC+ |

Hepsi 22 Aralık 2026'da baştan sona (bağlantı, çözme, ses seviyesi, şarkı adı) denendi. MP3 ve AAC / AAC+ yayınları
çalar. **HLS** (`.m3u8`) yayınları çalmaz: Kral FM, Best FM, Power Türk, Slow Türk şimdilik yok.

## Gerekenler

* GTA VI'ın **Xbox Series sürümü 1.0.2.1**, PC'de .asi dosyası yükleyen bir runtime ile (VODKA, larp, YOTIKZ ...).
  Denenen: **VODKA 0.9.0**. Oyunun başka bir sürümünde mod hiçbir şeyi değiştirmez, sadece log'a yazar.
* **Windows 11** ve internet bağlantısı.
* Başka bir şey kurmana gerek yok: Rust, Visual Studio ya da Windows SDK sadece modu kendin derlemek istersen gerekir.

## Kurulum

1. [Releases](../../releases) sayfasından `tr_radio.zip` dosyasını indir. İstersen SHA-256'sını
   `SHA256SUMS.txt` ile karşılaştır (PowerShell: `Get-FileHash tr_radio.zip`).
2. Oyunu kapat.
3. Zip'in içindeki `tr_radio.asi` dosyasını runtime'ın **`mods`** klasörüne koy (VODKA'da
   `vodka-win64\mods`; yoksa oluştur). Bir .asi yükleyici kullanıyorsan (VISE, ViceASI) onun klasörüne.
4. Oyunu aç, arabaya bin, radyo çarkından **TR Radyo**'yu seç.

İlk açılışta `mods` klasörüne `tr_radio.toml` (ayarlar) ve `tr_radio.log` (ne yaptığı) yazılır.

**Kaldırmak için:** `mods` klasöründen `tr_radio.asi`'yi ve `tr_radio` ile başlayan dosyaları ve klasörü sil.

## Ayarlar

`mods\tr_radio.toml` (Not Defteri ile açılır). Değiştirdikten sonra oyunu yeniden başlat.

```
radyo = Virgin Radio Türkiye | https://...yayın adresi... | https://...logo...
radyo = Radyo 45'lik | http://stream.radyo45lik.com:4545/
radyo = Kendi Radyom                # adres yoksa Radio Browser'dan bulunur
ses_db = 0                          # -20 ile +10 arası; oyunun radyolarına göre
kumanda = açık                      # kumandayla kanal değiştirme
klavye_sonraki = PageDown, MedyaSonraki
klavye_onceki = PageUp, MedyaOnceki
logo = açık                         # radyo logoları çarkta
```

* **Radyo çıkarmak:** satırını sil ya da başına `#` koy. Satırların sırası kanal sırasıdır.
* **Radyo eklemek:** `radyo = Adı | yayın adresi`. Adresi bilmiyorsan sadece `radyo = Adı` yaz.
* **Logo:** üçüncü kısım logonun resim adresi; `-` yazarsan TR Radyo simgesi görünür, boş bırakırsan
  Radio Browser'dakini kullanır. Resmin bir kısmı için sonuna `#kirp=x,y,genişlik,yükseklik` eklenebilir.
* **Tuş adları:** PageUp, PageDown, Home, End, Insert, Delete, F1-F12, A-Z, 0-9, Num0-Num9, Num+, Num-,
  MedyaSonraki, MedyaOnceki. Klavyeyle değiştirmek istemezsen: `klavye_sonraki = yok`.

## Sorun çözme

* **Çarkta TR Radyo yok:** `tr_radio.log`'a bak. "already active" yazıyorsa `mods` klasöründe çarka aynı
  şekilde istasyon ekleyen başka bir mod var (`vi_radio.asi`): onu klasörden çıkar. "unsupported game build"
  yazıyorsa oyunun sürümü 1.0.2.1 değil.
* **TR Radyo var ama ses yok:** çarkta "Bağlanıyor…" ya da "Bağlantı koptu" yazıyorsa radyonun sunucusuna
  ulaşılamıyor: internet bağlantına bak, başka radyoya geç. Bir radyo hep çalmıyorsa log'da sebebi yazar.
* **Ses çok kısık ya da yüksek:** `ses_db` ile ayarla (ör. `ses_db = 3`).
* **Kanal değişmiyor:** yalnızca TR Radyo çalarken ve oyun penceresi öndeyken değişir. Klavye tuşları oyunun
  tuşlarıyla çakışıyorsa `tr_radio.toml`'da başka tuş seç.
* Sorun bildirirken `tr_radio.log` dosyasını ekle.

## Nasıl çalışır

Oyunla ilgili kısım (çarka istasyon ekleme, istasyon adı, şarkı adı, simge, sesin oyunun ses oynatıcılarına
verilmesi, arabada dans) MIT lisanslı açık kaynak bir GTA VI modundan alındı, değiştirilmeden (bkz. `LICENSE`).
Radyo tarafı:

* `net.rs`: yayın WinHTTP ile okunur (Windows'un kendi TLS ve proxy ayarları).
* `icy.rs`: yayının içindeki şarkı adları (ICY StreamTitle; UTF-8 ve Windows-1254 Türkçe karakterler).
* `frames.rs`, `decode.rs`: MP3 ve ADTS AAC kareleri Windows'un Media Foundation çözücülerine gider (HE-AAC / AAC+
  dahil).
* `resample.rs`, `level.rs`: 48 kHz'e çevirme ve ITU-R BS.1770 ölçümüyle -14 LUFS'a getirme.
* `player.rs`, `radio.rs`: kopan bağlantıyı yeniden kurma, sesi oyuna 100-200 ms'lik parçalarla verme, kanal
  değiştirme, çarktaki ad, şarkı ve logo.
* `stations.rs`: ayar dosyası, Radio Browser araması, logolar (`tr_radio_cache.txt`, `tr_radio_logos\`).

Mod internetten sadece radyo yayınlarını, Radio Browser'ın cevaplarını ve radyo logolarını çeker; kendini
güncellemez, hiçbir şey göndermez.

## Derleme

Rust (MSVC araç zinciri; `asi/rust-toolchain.toml` 1.100.1'i kurar), Visual Studio Build Tools ve Windows SDK
gerekir.

```
cd asi
cargo build --release
```

Çıkan `tr_radio.dll`'in adını `tr_radio.asi` yap. Testler ve gerçek yayınlarla deneme (oyun gerekmez):

```
cargo test --release --lib
set TR_RADIO_URLS=http://stream.radyo45lik.com:4545/;https://trt.radyotvonline.net/trtfm
cargo test --release --lib live_streams -- --ignored --nocapture
cargo test --release --lib live_lookups -- --ignored --nocapture
```

## English

TR Radyo puts Turkish internet radio stations (Virgin Radio Türkiye, Radyo 45'lik, Süper FM, Joy Türk, Metro FM,
Power FM and more) on GTA VI's radio wheel as one station, played through the game's own audio at the game's
loudness, with song titles and station logos. Switch stations with d-pad left + B / X or Page Down / Page Up.
Needs the Xbox Series build 1.0.2.1 on a PC runtime that loads .asi files; install by putting `tr_radio.asi` in the
runtime's `mods` folder.

## Lisans

[MIT](LICENSE). Oyunla ilgili kodun telifi c4k3ss'e aittir (bkz. `LICENSE`). Rockstar Games, Take-Two Interactive ya
da radyo kuruluşlarıyla bir bağı yoktur. Oyun dosyası, radyo yayını ya da radyo logosu içermez: yayınlar ve logolar
oyun açıkken radyoların kendi adreslerinden çekilir.
