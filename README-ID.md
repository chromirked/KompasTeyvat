# KompasTeyvat

[![English](docs/lang-en.svg)](README.md) [![Bahasa Indonesia](docs/lang-id.svg)](README-ID.md)

KompasTeyvat menampilkan pin **HoYoLAB Interactive Map** di peta dan minimap Genshin Impact pada Windows. Pilih material, susun rute farming, lalu lihat panduan lokasi tanpa berpindah jendela. Kamu bisa mulai tanpa login.

**[Unduh untuk Windows x64](https://github.com/chromirked/KompasTeyvat/releases/latest/download/KompasTeyvat-Windows-x64.zip)** · [Riwayat rilis](https://github.com/chromirked/KompasTeyvat/releases) · [Video demo lengkap, 60 detik](https://github.com/chromirked/KompasTeyvat/releases/download/v1.0.0/KompasTeyvat-Showcase-v2.mp4)

[![Cuplikan pemilihan pin, rute Mualani, minimap dan Guide Card](docs/demo.gif)](https://github.com/chromirked/KompasTeyvat/releases/download/v1.0.0/KompasTeyvat-Showcase-v2.mp4)

*Klik cuplikan untuk membuka MP4 dengan suara. Angka progres di bagian desktop memakai data contoh.*

## Mulai menggunakan KompasTeyvat

1. Ekstrak seluruh ZIP ke folder yang bisa kamu tulis. Biarkan `KompasTeyvat.exe` dan `WebView2Loader.dll` berdampingan.
2. Jalankan `KompasTeyvat.exe` dan pilih **Ya** saat Windows meminta izin administrator. Kalau kamu memilih **Tidak**, aplikasi menampilkan petunjuk lalu berhenti. Untuk mencoba lagi, klik kanan EXE dan pilih **Run as administrator**. Tunggu unduhan awal data peta selesai.
3. Pilih **Local** di **Profile** jika ingin bermain tanpa menghubungkan akun. Di **Exploration**, pilih peta dan kategori pin.
4. Buka Genshin Impact dan tekan `M`. Untuk rute karakter, buka **Farming**, pilih karakter dan material, lalu aktifkan rute.

## Cara kerja overlay dan risiko ban

**KompasTeyvat melacak peta yang terlihat di layar tanpa membaca atau menulis memori game dan tanpa menyuntikkan DLL.** Aplikasi berjalan terpisah di Windows. Saat kamu menggeser atau memperbesar peta, aplikasi mencocokkan penanda pada gambar layar dengan data peta di PC, lalu menggambar ulang pin di jendela transparannya sendiri.

| Pertanyaan | Cara kerja |
| --- | --- |
| Bagaimana aplikasi mengenali game? | [Modul tangkapan layar Windows](rust/crates/kt-win32/src/capture.rs) memeriksa informasi jendela dan proses seperti nama berkas aplikasi. [Pelacakan](rust/crates/kt-app/src/tracking.rs) menganalisis gambar layar secara lokal. Koordinat tidak diambil dari memori game. |
| Kenapa ada DLL di dalam ZIP? | `WebView2Loader.dll` memuat komponen browser untuk [jendela login HoYoLAB](rust/crates/kt-app/src/webview_bridge.rs). KompasTeyvat tidak menyuntikkan DLL ini atau kode lain ke proses Genshin Impact. |
| Apakah file game diubah? | Overlay [peta](rust/crates/kt-hud/src/mmap_overlay.rs) dan [minimap](rust/crates/kt-hud/src/radar_map.rs) tampil di jendela terpisah tanpa mengubah berkas game. Jika dipilih, [fitur peluncuran borderless](rust/crates/kt-win32/src/game_settings.rs) menjalankan game dengan argumen tampilan. |
| Apakah farming berjalan otomatis? | Tidak. [Hotkey Windows](rust/crates/kt-win32/src/hotkey.rs) mengendalikan aplikasi pendamping. Rute bisa berpindah ke target berikutnya, tetapi kamu tetap berjalan, teleport, dan mengambil item sendiri. |

### Data apa yang diakses?

| Pilihan | Data dan akses |
| --- | --- |
| **Local** | Tidak memerlukan login. Tanda pin disimpan di PC. Katalog, ikon, dan data peta tetap memerlukan internet. |
| **Account** | Halaman [HoYoLAB](https://act.hoyolab.com/ys/app/interactive-map/index.html) dibuka dalam proses WebView2 dengan profil tersendiri. Halaman memakai sesi login untuk membaca dan menyinkronkan pin, termasuk permintaan menandai atau menghapus tanda di peta akun. |
| **Pembaruan** | GitHub menerima permintaan HTTPS untuk mengecek rilis dan, setelah disetujui, mengunduh paket. [Updater](rust/crates/kt-app/src/updater.rs) memakai klien terpisah tanpa cookie HoYoLAB. |

KompasTeyvat tidak menyediakan formulir kata sandi sendiri. [Kode sinkronisasi](rust/crates/kt-app/src/webview_bridge.rs) berjalan di halaman WebView2, memeriksa indikator login dari cookie dan penyimpanan lokal serta membaca respons jaringan halaman. Pesan sinkronisasi ke aplikasi berisi status login, ID peta, nama, URL avatar, dan ID pin. Kata sandi dan nilai cookie tidak termasuk dalam pesan itu. Fitur ini memerlukan kepercayaan pada aplikasi yang membuka halaman login. Pilih **Local** jika tidak ingin memberikan akses sesi tersebut.

Secara default, `%LOCALAPPDATA%\KompasTeyvat\cache\overlay_state\progress.json` menyimpan preferensi, progres, dan data profil tersinkron. Cookie sesi dapat bertahan di `cache\webview2_profile`. Jangan bagikan folder cache. Pada PC bersama, pilih **Sign Out** di **Profile** untuk meminta penghapusan profil lokal. Beralih ke Local saja tidak menghapus sesi. [Lihat penyimpanan dan proses keluar akun](rust/crates/kt-app/src/app_core.rs).

## Fitur Utama

- **HoYoLAB Lokal (Tanpa Login)** & **Login HoYoLAB (Sinkron Akun)** dalam satu antarmuka *native* yang sama.
- **Peta (`M`)** mengikuti pergeseran dan perubahan skala peta. Pin memudar saat peta digeser cepat.
- **Minimap In-Game Langsung** — ikon tampil di dalam lingkaran minimap kiri atas (mendukung mode *North-Up* maupun *Follow View*).
- **Farming Karakter (Auto-Update)** — memuat katalog karakter & material *ascension* dari `gi.yatta.moe` dengan pilihan granular (*Local Specialty*, *Mob Drop*, *World Boss*).
- **HoYoLAB Guide Card** menampilkan petunjuk di bawah foto lokasi. Jika teks dalam bahasa pilihanmu kosong, kartu akan mencari petunjuk dalam bahasa lain dan menandainya dengan **EN** atau **ID**. Beberapa pin hanya punya foto. Tekan `Alt + H` saat menjelajah atau `Shift + Klik Kiri` di peta untuk membuka kartu, lalu `Alt + N` untuk melihat tip berikutnya.
- **Bahasa Katalog `EN | ID`** — ubah bahasa tampilan dan nama pin melalui **Settings / Pengaturan**.
- **Eksplorasi** — pilih peta dan kategori, lalu klik kartu untuk menampilkan atau menyembunyikan pin. Klik bintang atau klik kanan untuk menambah favorit per peta.
- **Progres** — lihat jumlah pin terkumpul per kategori. Mode Akun menghitung gabungan pin lokal dan HoYoLAB. Pindah mode melalui **Profil**.
- **Status pelacakan** — arahkan kursor ke status di bar atas untuk melihat posisi dan informasi lantai.

## Hotkey

Peta dan minimap menyorot satu collectible terdekat yang belum ditandai dari kategori Oculus yang kamu aktifkan. Ini termasuk Crimson Agate, Lumenspar, Plume of Purifying Light, dan Spirit Carp. Setelah kamu menandai pin, lingkaran berpindah ke target berikutnya.

- **Ungu penuh (hingga 65 m)** — `Alt + F` menandai pin ini dan `Alt + H` membuka panduannya.
- **Ungu putus-putus (lebih dari 65 m hingga 120 m)** — `Alt + H` membuka panduannya. Dekati pin dulu untuk menandainya. Kalau kamu menekan `Alt + F` sekarang, pin lain yang lebih dekat bisa ikut tertandai.
- Jika tidak ada collectible dalam jangkauan sebuah hotkey, hotkey itu kembali memilih pin aktif lain.

| Hotkey | Fungsi |
| :--- | :--- |
| `Alt + M` | Tampilkan atau sembunyikan pin di peta (`M`) |
| <kbd>Alt</kbd> + <kbd>&#96;</kbd> | Tampilkan atau sembunyikan pin minimap |
| `Alt + H` | Buka panduan target dalam radius 120 m atau tutup kartu yang sedang terbuka |
| `Alt + N` | Ganti tip / foto panduan berikutnya |
| `Alt + F` | Tandai target dalam radius 65 m |
| `Alt + T` | Undo tanda pin terakhir |
| `Shift + Klik Kiri` | Buka Guide Card pin di bawah kursor (Map `M`) |
| `Shift + Klik Kanan` | Tandai (*mark*) pin di bawah kursor (Map `M`) |

## Pembaruan aplikasi

Saat jendela aktif, KompasTeyvat mengecek rilis stabil terbaru di GitHub saat dibuka dan setiap enam jam. Kamu juga bisa memilih **Pengaturan → Cek pembaruan**. Saat aplikasi tersembunyi di tray, buka kembali jendelanya untuk melihat pemberitahuan.

- **Perbarui dan mulai ulang** mengunduh ZIP dan tanda tangan digitalnya. Aplikasi memeriksa versi dan tanda tangan Ed25519 sebelum mengganti EXE, lalu menjalankan versi baru. Salinan lama disimpan sebagai `KompasTeyvat-<versi>.previous`.
- **Nanti** menunda tawaran versi tersebut sampai aplikasi dibuka ulang. Versi yang lebih baru tetap bisa ditawarkan. Kamu bisa membuka kembali tawaran di Pengaturan.
- Jika verifikasi gagal, DLL berubah, atau folder terkunci, hentikan aplikasi lewat tray dan gunakan ZIP lengkap dari [halaman rilis](https://github.com/chromirked/KompasTeyvat/releases). Jika tanda tangan tidak cocok, jangan gunakan file yang gagal diperiksa.

## Merekam demo dengan OBS

Map, Minimap, dan Guide Card bisa langsung direkam tanpa pengaturan tambahan di KompasTeyvat.

1. Di OBS, tambahkan **Display Capture** dan pilih monitor game. Letakkan sumber ini di atas Game Capture atau Window Capture karena overlay tampil di jendela terpisah.
2. Cek pin di pratinjau OBS sebelum merekam. Seluruh layar ikut terekam, termasuk notifikasi dan UID yang terlihat.

## Cara Build

Jalankan perintah berikut di PowerShell dari folder utama repositori.

```powershell
.\build.ps1
```

Hasil siap pakai tersimpan di `dist\KompasTeyvat.exe` bersama `dist\WebView2Loader.dll`.
