# Zalo Native cho Linux

**Ứng dụng Zalo trên Linux, phát triển bằng Rust với giao diện native.**

Dự án kết hợp giao diện `egui`/`eframe`, lịch sử trò chuyện lưu bằng SQLite và các tác vụ nền xử lý kết nối. Ứng dụng hiển thị trực tiếp, không dùng WebView; đồng thời tận dụng bộ màu, phông chữ và biểu tượng Zalo có sẵn trong kho mã để giữ trải nghiệm quen thuộc.

**Hiện trạng: bản thử nghiệm đang được phát triển.** Đăng nhập QR, khôi phục phiên, nhận tin nhắn văn bản và ảnh đã được sử dụng với tài khoản thực. Ứng dụng chưa hoàn thiện toàn bộ tính năng; gửi–nhận hai chiều, đồng bộ đầy đủ và độ ổn định khi chạy lâu vẫn cần được xác nhận thêm. Dự án chưa có kết quả so sánh hiệu năng trên các tác vụ tương đương.

Đây là dự án cộng đồng, không thuộc Zalo hay VNG và không phải ứng dụng chính thức của các đơn vị này.

## Những gì ứng dụng hiện có

- **Đăng nhập bằng QR:** tự kiểm tra phiên đã lưu khi mở ứng dụng; nếu chưa đăng nhập thì hiển thị QR. Phiên được xác nhận hết hạn sẽ yêu cầu quét lại; lỗi kết nối tạm thời vẫn giữ phiên và cho phép thử lại.
- **Đọc lịch sử và soạn nháp khi ngoại tuyến:** giữ lịch sử, tên liên hệ/nhóm và bản nháp riêng cho từng cuộc trò chuyện. Nội dung chỉ hiển thị khi đã xác minh được trạng thái hội thoại ẩn; nếu lần kiểm tra mới thất bại, ứng dụng tạm giữ kín nội dung. Người gửi chưa xác định được tên có nhãn thay thế trung tính.
- **Tôn trọng hội thoại đã ẩn trên Zalo:** loại khỏi danh sách thông thường; tìm tên và nhập PIN Zalo hiện có để mở riêng hội thoại được chọn.
- **Hiển thị nội dung nhận được:** văn bản, thông báo hệ thống, sticker (tĩnh và động, hiển thị không nền), ảnh và một số thẻ OA/nội dung được chia sẻ. Hỗ trợ PNG/JPEG/WebP và một phần JPEG XL tĩnh; ảnh đã tải có thể mở trong khung xem của ứng dụng.
- **Xem ảnh gốc trong ứng dụng** (bản đang phát triển). Mở ảnh rồi chọn **Xem ảnh gốc**; chuyển giữa **Vừa khung** và **100%** để cuộn xem chi tiết. Hỗ trợ ảnh tĩnh tối đa 8 MiB, 4096 px mỗi chiều. Có hủy/thử lại; ảnh vượt giới hạn vẫn tải xuống hoặc mở trong trình duyệt được.
- **Trả lời và gửi tệp:** trả lời tin văn bản thường, gửi một tệp tối đa 100 MiB hoặc một ảnh HD tĩnh, có tiến độ và nút hủy. Ảnh HD có bản xem trước và chú thích.
- **Gửi nhiều tệp** (bản đang phát triển). Chọn hoặc kéo thả từ 2 đến 10 tệp, tối đa 100 MiB mỗi tệp; kiểm tra hội thoại nhận và thứ tự trước khi gửi. Ứng dụng gửi từng tệp, đợi xác nhận riêng rồi mới gửi tệp kế tiếp. Khi hủy, lỗi hoặc chưa rõ kết quả, danh sách dừng lại. Sau lỗi hoặc hủy đã xác định chưa gửi, bấm **Gửi tệp** để chỉ gửi phần chưa gửi. Khi có tệp chưa rõ kết quả hoặc đang chờ lưu xác nhận, chọn **Giữ tệp chưa gửi** để bỏ phần đã nhận/chưa rõ và chủ động gửi tiếp phần chắc chắn chưa gửi; tệp đã xác nhận hoặc chưa rõ kết quả không được gửi lại. Chữ đang soạn được giữ riêng. Danh sách chỉ nằm trong bộ nhớ khi ứng dụng đang mở, không tự tiếp tục sau khi khởi động lại. Luồng này còn cần xác nhận trên tài khoản thực.
- **Gửi album ảnh HD** (bản đang phát triển). Dùng nút ảnh để chọn từ 2 đến 6 ảnh, trong giới hạn tài khoản. Kiểm tra thứ tự trên khay xem trước rồi chọn **Gửi album**. Phần chữ đang soạn được giữ riêng. Nếu album chỉ gửi được một phần, ứng dụng báo số ảnh đã xác nhận và dừng các ảnh còn lại.
- **Tin nhắn thoại** (bản đang phát triển). Bấm nút mic để thu tối đa 60 giây, rồi nghe lại, hủy hoặc gửi. Phần chữ đang soạn được giữ riêng. Thu và phát cần FFmpeg và hệ thống âm thanh tương thích PulseAudio, chẳng hạn PipeWire có `pipewire-pulse`. Thu MP3 dùng bộ mã hóa `libmp3lame`.
- **Xóa tin ở phía mình** (bản đang phát triển). Bấm chuột phải vào một tin văn bản thường đủ điều kiện, chọn xóa và xác nhận phạm vi. **Xóa chỉ ở phía tôi** gửi yêu cầu đến Zalo khi phiên hỗ trợ đồng bộ. **Xóa trên thiết bị này** chỉ cập nhật hồ sơ Linux hiện tại.
- **Nhận thao tác xóa từ thiết bị khác.** Với tin văn bản thường có đủ định danh, Linux tự cập nhật khi nhận được sự kiện xóa phía mình từ cùng tài khoản. Phần chữ đang soạn được giữ riêng.
- **Gửi ảnh gốc** (bản đang phát triển). Chọn **Ảnh gốc** khi Zalo xác nhận quyền cho tài khoản. Chế độ này giữ dữ liệu nén của JPEG tối đa 5 MiB và 2560 px mỗi chiều, bỏ metadata APP1. Dùng nút đính kèm tệp để gửi nguyên từng byte, kể cả metadata.
- **Sticker và cảm xúc.** Gửi sticker mặc định, tìm theo từ khóa hoặc mở **Bộ nhãn dán** để duyệt và gửi từ các bộ công khai mà phiên Zalo trả trực tiếp trong danh mục. Menu chuột phải có sáu cảm xúc và thao tác sao chép nhiều tin văn bản trên trang hiện tại.
- **Chuyển tiếp và thu hồi:** chuyển tiếp một tin văn bản đủ điều kiện từ chat cá nhân hoặc nhóm thường dưới 100 thành viên đến tối đa 10 đích. Có thể chọn cả bạn bè và nhóm đủ điều kiện, rồi xem kết quả từng đích. Bấm chuột phải và chọn **Thu hồi** cho tin văn bản thông thường do bạn gửi còn trong thời hạn cho phép. Thu hồi áp dụng trong chat cá nhân và nhóm thường tối đa 100 thành viên mà bạn vẫn tham gia.
- **Chuyển tiếp một ảnh JPEG** (bản đang phát triển). Trong chat riêng, chọn **Chuyển tiếp** cho một ảnh JPEG tĩnh đủ điều kiện, tối đa 5 MiB, rồi chọn một người bạn hoặc một nhóm thường dưới 100 thành viên trong danh bạ đã đồng bộ. Ứng dụng kiểm tra lại thành viên, quyền gửi và trạng thái mã hóa của nhóm trước khi gửi. Ứng dụng tải, xử lý và gửi lại ảnh qua luồng chuyển tiếp của Zalo. Ảnh cần có đủ định danh gốc và được xác nhận không phải tin tự xóa. Với ảnh cũ thiếu dữ liệu, ứng dụng chờ Zalo trả lại tin gốc để kiểm tra. Chưa hỗ trợ nguồn ảnh từ nhóm, nhiều đích nhận cùng lúc, album, nhiều ảnh, ảnh gốc, E2EE hoặc ảnh kèm thuộc tính trình bày chưa hỗ trợ. Kết quả chưa rõ được giữ qua lần mở lại để chặn gửi trùng. Luồng này còn cần xác nhận trên tài khoản thực.
- **Chuyển tiếp một tệp** (bản đang phát triển). Trong chat riêng, chọn **Chuyển tiếp** cho một tệp thường đủ điều kiện, tối đa 100 MiB, rồi chọn một bạn bè hoặc một nhóm thường dưới 100 thành viên. Với nhóm nhận, ứng dụng xác minh lại thành viên, quyền gửi và trạng thái mã hóa trước khi tải nguồn, tải lên và gửi. Ứng dụng tải theo luồng, đối chiếu kích thước và MD5 gốc rồi tải lên lại; chữ đang soạn được giữ nguyên. Nguồn phải có định danh và bằng chứng không tự xóa. Đã hỗ trợ metadata tệp thường có `fileId` hợp lệ; tệp cũ từng bị từ chối không tự được mở quyền chuyển tiếp. Xem [phạm vi chuyển tiếp tệp](rust-client/PROTOCOL_FILES.md#forwarding-one-stored-ordinary-file). Chưa hỗ trợ nguồn từ nhóm, thư mục, tệp cloud/mã hóa hoặc nhiều đích. Kết quả chưa rõ được giữ qua lần mở lại để chặn gửi trùng. Luồng này còn cần xác nhận trên tài khoản thực.
- **Thu hồi ảnh và tệp** (bản đang phát triển). Bấm chuột phải vào ảnh hoặc tệp đã gửi từ ứng dụng Linux và được Zalo xác nhận, rồi chọn **Thu hồi** trong thời hạn cho phép. Với album, chọn từng ảnh cần thu hồi. Sau khi Zalo xác nhận, khung xem đóng và lượt tải đang chạy của tin đó dừng. Các bản đã tải ra máy vẫn ở thư mục lưu.
- **Theo dõi tin mới:** lọc hội thoại **Chưa đọc** theo các tin mới nhận trên máy này. Tin gửi hiện trạng thái chuyển/đã xem khi có dữ liệu xác nhận.
- **Thông báo Linux:** mặc định chỉ báo **Bạn có tin nhắn mới**. Bật xem trước nội dung ở **bánh răng → Thông báo**. Hội thoại ẩn hoặc đang tắt thông báo không phát cảnh báo.
- **Tạo nhóm** (bản đang phát triển). Bấm **+ → Mở hội thoại → Tạo nhóm**, nhập tên và chọn từ 2 đến 10 bạn bè trong danh bạ đã đồng bộ. Kiểm tra tên sẽ dùng rồi bấm **Tạo nhóm**. Kết quả cho biết số người Zalo xác nhận thêm, nếu có. Sau đó mở **Danh bạ → Nhóm → Cập nhật** để tìm nhóm. Lượt chưa rõ kết quả không được gửi lại với cùng tập thành viên.
- **Thành viên nhóm:** mở **Thông tin hội thoại → Thành viên** để xem danh sách theo quyền của bạn, tối đa 50 người mỗi trang. Với nhóm thường tối đa 100 thành viên, bạn có thể mời một người bạn hoặc rời nhóm nếu quyền hiện tại cho phép. Hội thoại đã rời vẫn mở được để đọc lịch sử đã lưu.
- **Nhắc tên trong nhóm.** Gõ `@` rồi chọn thành viên bằng chuột hoặc phím ↑/↓ và Enter. Chọn **Nhắc tất cả · @All** khi nhóm nằm trong giới hạn Zalo xác nhận và bạn có quyền gửi. Gõ `@All` mà chưa chọn gợi ý chỉ gửi văn bản thường.
- **Ghim tin nhắn nhóm** (bản đang phát triển). Bấm chuột phải vào tin văn bản để ghim hoặc bỏ ghim nếu có quyền. Mở **Thông tin hội thoại → Tin nhắn đã ghim** để cập nhật danh sách và đi đến tin đã lưu trên máy. Tính năng cần dịch vụ bảng nhóm v2 của Zalo.
- **Tải tin cũ trong nhóm** (bản đang phát triển). Khi tới đầu lịch sử đã lưu, chọn **Tải tin cũ từ Zalo**, rồi **Xem trang trước** để đọc phần vừa lưu. Tính năng tải từng trang tin văn bản trong nhóm thường đủ điều kiện và cần phiên Zalo bật lịch sử nhóm.
- **Thông tin hội thoại:** số tin và khoảng thời gian đã lưu, cùng danh sách ảnh, tệp và liên kết từng xuất hiện trong lịch sử; bấm một mục để mở trong trình duyệt.
- **Thích ứng với kích thước cửa sổ:** bố cục rộng và gọn giữ lại hội thoại đang chọn cùng bản nháp. Cỡ chữ và giới hạn khung ảnh được giữ nhất quán khi thay đổi kích thước.
- **Giao diện thiết kế lại, sáng và tối:** có chế độ sáng, tối, theo hệ thống và tùy chỉnh; nút **Sáng/Tối** ở thanh bên đổi nhanh, lựa chọn được lưu theo từng hồ sơ. Phông chữ và biểu tượng vẫn là bộ Zalo có sẵn.
- **Phím tắt soạn tin:** `Enter` gửi, `Ctrl+Enter` (hoặc `Shift+Enter`) xuống dòng. Ứng dụng không gửi khi bộ gõ tiếng Việt đang soạn chữ.
- **Có thông tin chẩn đoán:** lỗi kết nối hiển thị giai đoạn/nhóm lỗi, kèm nhật ký có giới hạn dung lượng để hỗ trợ điều tra.

Trong nhóm thường đủ điều kiện, bấm **Xem bình chọn** để tải câu hỏi và các lựa chọn. Số phiếu hiện khi Zalo cho phép. Với bình chọn đang mở mà bạn chưa tham gia, chọn phương án rồi bấm **Gửi phiếu**. Bản đang phát triển cho phép đánh dấu nhiều phương án khi cài đặt bình chọn cho phép. Khi chưa rõ kết quả, dùng **Cập nhật bình chọn** để kiểm tra trạng thái.

Trong bản đang phát triển, với bình chọn đang mở và công khai kết quả, chọn **Đổi phiếu** để sửa lựa chọn rồi bấm **Lưu phiếu**. Để rút phiếu, chọn **Bỏ chọn tất cả**, sau đó bấm **Rút phiếu**. Ứng dụng giữ yêu cầu chưa xác nhận qua lần mở lại để tránh gửi trùng.

Thẻ bình chọn đang mở tự tải lại khi nhận thông báo khớp từ Zalo. Ứng dụng đợi thao tác chọn, sửa hoặc gửi phiếu kết thúc rồi mới cập nhật.

Trong bình chọn công khai kết quả còn mở và cho phép bổ sung lựa chọn, dùng **Thêm phương án** để nhập một lựa chọn rồi bấm **Lưu phương án**. Phiếu đã chọn được giữ lại. Khi kết quả gửi chưa rõ, có thể cập nhật để xem trạng thái mới. Ứng dụng vẫn khóa gửi thêm qua lần mở lại để tránh tạo trùng phương án.

Người tạo bình chọn, trưởng nhóm hoặc quản trị viên đủ quyền có thể chọn **Đóng bình chọn** và xác nhận để kết thúc trước hạn. Nếu chưa rõ kết quả, dùng **Cập nhật bình chọn** để đọc lại trạng thái từ Zalo.

Khi tạo, có thể chọn **Ghim bình chọn**. Ứng dụng kiểm tra quyền ghim và chỗ trống trước khi gửi, rồi đọc lại bảng ghim để xác nhận. Nếu đã tạo nhưng chưa xác nhận được ghim, ứng dụng báo riêng trạng thái này và không tạo lại bình chọn.

Trong bản đang phát triển, dùng biểu tượng **Tạo bình chọn** trên thanh soạn tin của nhóm để nhập câu hỏi và từ 2 đến 30 phương án. Có thể bật **Cho thành viên thêm phương án** khi tạo bình chọn công khai kết quả. Bật ẩn kết quả sẽ tắt quyền thêm phương án. Ba tùy chọn **Chọn nhiều**, **Ẩn danh** và **Ẩn kết quả trước khi bỏ phiếu** hoạt động độc lập. Tùy chọn ẩn kết quả chỉ cho xem số phiếu sau khi Zalo xác nhận người xem đã bỏ phiếu. Mục **Thời hạn** có bốn mốc nhanh, chế độ không giới hạn và **Ngày giờ tùy chọn**. Nhập ngày theo `DD/MM/YYYY` và giờ theo `HH:MM` trên thiết bị. Nếu ứng dụng báo chưa rõ kết quả, hãy kiểm tra tin nhắn trong nhóm. Ứng dụng chặn gửi lại cùng bản nháp và cài đặt qua cả lần mở lại.

## Ảnh chụp giao diện

Các ảnh dưới đây là **ảnh giả lập**: chụp từ chế độ `--demo` với hội thoại tự tạo, không có tài khoản hay tin nhắn thật. Ảnh lấy từ chính cửa sổ ứng dụng (xem [VALIDATION.md](rust-client/VALIDATION.md) để tái tạo).

| Sáng | Tối |
| --- | --- |
| ![Hội thoại, chế độ sáng](rust-client/docs/screenshots/chat-light.png) | ![Hội thoại, chế độ tối](rust-client/docs/screenshots/chat-dark.png) |

| Danh bạ | Thông tin hội thoại |
| --- | --- |
| ![Danh bạ](rust-client/docs/screenshots/directory-light.png) | ![Thông tin hội thoại](rust-client/docs/screenshots/info-light.png) |

| Cài đặt giao diện | Đăng nhập QR | Cửa sổ nhỏ (640×480) |
| --- | --- | --- |
| ![Cài đặt giao diện](rust-client/docs/screenshots/settings-dark.png) | ![Đăng nhập QR](rust-client/docs/screenshots/login-qr.png) | ![Cửa sổ nhỏ, chế độ tối](rust-client/docs/screenshots/compact-dark.png) |

## Cài đặt nhanh bằng gói `.deb` / `.rpm`

Gói **2.0.6-1** dành cho Linux x86_64, dựng trên Ubuntu 20.04 với glibc 2.31. Khi mở hồ sơ bằng bản này, ứng dụng nâng cơ sở dữ liệu lên schema 26. [Ghi chú 2.0.6](changelogs/RELEASE-v2.0.6.md)

```bash
# Ubuntu / Debian
sudo apt install ./zalo-native_2.0.6-1_amd64.deb

# Fedora / RHEL / AlmaLinux / Rocky (yum dùng cùng lệnh)
sudo dnf install ./zalo-native-2.0.6-1.x86_64.rpm
```

Mở **Zalo Native** từ menu ứng dụng hoặc chạy `zalo-native --live`; `zalo-native --demo` mở bản dùng thử. Gỡ cài đặt bằng `sudo apt remove zalo-native` hoặc `sudo dnf remove zalo-native`. Gói độc lập với gói Electron `zalo` và có thể cài cùng lúc. Hiện chưa có kho `apt`/`dnf` để tự cập nhật: muốn nâng cấp, cài gói mới hơn theo cùng lệnh.

Tự đóng gói (cần Docker và kết nối mạng; mọi thành phần tải về đều được ghim phiên bản và mã băm):

```bash
./scripts/rust/package.sh            # tạo dist/rust/*.deb, *.rpm và SHA256SUMS
./scripts/rust/package/verify.sh     # cài thử bằng apt/dnf trong container sạch
```

## Biên dịch và chạy

### Cài các gói cần thiết trên Linux

Đây là ứng dụng chạy trong môi trường người dùng: hãy chọn gói theo **bản phân phối Linux**, không cần biên dịch riêng theo phiên bản kernel hay cài kernel headers. Giao diện cần phiên đăng nhập desktop và trình điều khiển đồ họa hỗ trợ OpenGL phù hợp với phần cứng.

Môi trường kiểm thử hiện tại là Linux x86_64. Tên gói dưới đây đã được đối chiếu với danh mục của từng bản phân phối; chưa có nghĩa là ứng dụng đã được biên dịch và kiểm tra giao diện đầy đủ trên tất cả các hệ này.

**Ubuntu / Debian** — [gói trên Ubuntu](https://packages.ubuntu.com/noble/libgl1-mesa-dev), [gói trên Debian](https://packages.debian.org/trixie/libxkbcommon-x11-0):

```bash
sudo apt update
sudo apt install build-essential pkg-config git curl ca-certificates python3 \
  libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev libx11-dev libgl1-mesa-dev
```

**Fedora** — [gói phát triển OpenGL](https://packages.fedoraproject.org/pkgs/libglvnd/libglvnd-devel/):

```bash
sudo dnf install gcc gcc-c++ make pkgconf-pkg-config git curl ca-certificates python3 \
  libxkbcommon-devel libxkbcommon-x11 wayland-devel libX11-devel libglvnd-devel
```

**Arch Linux** — [bộ công cụ biên dịch](https://archlinux.org/packages/core/any/base-devel/), [thư viện bàn phím X11](https://archlinux.org/packages/extra/x86_64/libxkbcommon-x11/):

```bash
sudo pacman -Syu --needed base-devel git curl ca-certificates python \
  libxkbcommon libxkbcommon-x11 wayland libx11 libglvnd
```

### Tải mã nguồn

```bash
git clone https://github.com/dungnd90tn/Zalo-For-Linux.git
cd Zalo-For-Linux
```

Các lệnh bên dưới được chạy từ thư mục gốc của kho mã, trừ khi có ghi chú khác.

### Cài bộ công cụ Rust và biên dịch

Cài `rustup` theo [hướng dẫn chính thức của Rust](https://rust-lang.org/tools/install/), sau đó mở lại terminal để các công cụ có trong `PATH`. Dự án cố định **Rust 1.99.1**, kèm `rustfmt` và `clippy`, trong [rust-toolchain.toml](rust-client/rust-toolchain.toml):

```bash
rustup toolchain install 1.99.1 --profile minimal --component rustfmt --component clippy
(cd rust-client && cargo fetch --locked)
./scripts/rust/build.sh --offline
```

Lần tải thư viện cần kết nối mạng. Khi đã có đủ thư viện trong bộ nhớ đệm, có thể biên dịch và kiểm tra bằng các lệnh ngoại tuyến. Script của dự án tự chọn bộ công cụ đã cố định; nếu gọi Cargo trực tiếp, hãy chạy trong `rust-client/`. Nếu dùng thư mục đích Cargo tùy chỉnh, thay đường dẫn mặc định của tệp thực thi trong các ví dụ dưới đây cho phù hợp.

### Dùng thử không cần tài khoản

```bash
./scripts/rust/run.sh --demo
```

Chế độ demo dùng hội thoại giả lập, không kết nối đến Zalo. Để kiểm tra tác vụ nền và lưu trữ mà không mở cửa sổ:

```bash
./scripts/rust/run.sh --demo --headless
```

### Đăng nhập Zalo

```bash
./scripts/rust/run.sh --live
```

Script biên dịch với các tính năng kết nối và bộ giải mã Signal rồi mở ứng dụng. Ở lần đầu, quét mã QR và xác nhận đăng nhập trên điện thoại. Những lần sau ứng dụng tự kiểm tra phiên đã lưu. Đăng nhập bằng số điện thoại chưa khả dụng.

Sau khi biên dịch bản live, có thể chạy trực tiếp mà không cần Cargo:

```bash
./rust-client/target/release/zalo-rust --live
```

Để tự biên dịch bản live có hỗ trợ nhận văn bản mã hóa đầu cuối ở chat riêng, dùng `./scripts/rust/build.sh --offline --features live,signal-crypto`. Lệnh `--doctor` báo `live_e2ee_compiled` để xác nhận bản đang chạy có bộ giải mã. Việc tải bù cần khóa PC đang hoạt động và tin Zalo còn giữ cho thiết bị đó.

### Mở hội thoại đã ẩn

Nhập tên trong ô tìm kiếm, chọn kết quả hội thoại ẩn rồi nhập **PIN Zalo hiện có gồm 4 chữ số**. PIN đúng chỉ mở hội thoại vừa chọn. Chuyển sang hội thoại khác, quay lại danh sách, mở danh bạ, đăng xuất hoặc khởi động lại ứng dụng sẽ khóa lại. Client Linux chưa hỗ trợ tạo, đặt lại PIN hay bỏ ẩn hội thoại.

Ứng dụng lấy danh sách ẩn mới khi mở, khi cửa sổ được lấy nét trở lại và định kỳ khoảng 30 giây. Thay đổi trên điện thoại **chưa được đồng bộ tức thời**. Khi chưa xác minh được danh sách, nội dung được giữ kín, kể cả lịch sử đã lưu; bấm avatar để xem trạng thái hoặc chọn **Kiểm tra lại quyền riêng tư**.

### Thêm ứng dụng vào menu Linux

Biên dịch bản live ngay trước khi cài: mục trong menu chạy với `--live`, trong khi một lần biên dịch mặc định/demo sau đó có thể ghi đè tệp thực thi trong thư mục mã nguồn.

```bash
./scripts/rust/build.sh --offline --features live,signal-crypto
python3 scripts/rust/install-desktop.py --dry-run
python3 scripts/rust/install-desktop.py
```

Mở **Zalo Native** từ menu ứng dụng. Trình cài đặt sao chép tệp thực thi, tạo mục ứng dụng cho người dùng hiện tại và cài biểu tượng Zalo có sẵn. Quá trình này không mở ứng dụng, bật tự khởi động hay thay đổi hồ sơ.

Sau mỗi lần biên dịch bản mới, chạy lại trình cài đặt để cập nhật bản đã cài, rồi đóng cửa sổ cũ và mở lại Zalo Native. Xem [tích hợp desktop](rust-client/linux/README.md) để biết vị trí các tệp, cách chọn tệp thực thi và cài thử vào thư mục riêng.

## Những phần còn cần hoàn thiện

[Bảng đối chiếu tính năng](rust-client/FEATURE_PARITY.md) phân biệt phần đã triển khai với phần đã được kiểm chứng. Các nhóm việc chính còn lại:

| Nhóm | Phần còn thiếu hoặc cần xác nhận |
| --- | --- |
| Nhắn tin | Xác nhận đầy đủ gửi–nhận cá nhân/nhóm với tài khoản thực, kết nối lại và vận hành lâu dài |
| Đồng bộ | Lịch sử chat cá nhân, lịch sử ngoài phần văn bản nhóm được hỗ trợ, thành viên nhóm lớn và cộng đồng, xác nhận tải ảnh đại diện trên tài khoản thực |
| Nội dung | Gửi ảnh gốc ngoài phạm vi JPEG hiện tại, tin thoại mã hóa, tiếp tục lượt tải dở và các mẫu thẻ OA còn lại |
| Thao tác tin nhắn | Ghim trong chat cá nhân, cập nhật tin ghim theo thời gian thực, chuyển tiếp tệp ngoài phạm vi một tệp thường giữa hai chat riêng, chuyển tiếp ảnh ngoài phạm vi một JPEG từ chat riêng đến một người bạn hoặc nhóm thường (nguồn nhóm, nhiều đích, album, nhiều ảnh), thu hồi ảnh và tệp gửi từ thiết bị khác, xác nhận nhắc tất cả/chuyển tiếp/thu hồi/đồng bộ xóa trên thiết bị thật, nhập số chưa đọc từ lịch sử và xác nhận lấy bù cảm xúc khi kết nối lại |
| Quản lý nhóm | Ảnh đại diện khi tạo nhóm, nhóm lớn/cộng đồng, xóa thành viên, chuyển quyền trưởng nhóm, mời nhiều người và tham gia lại nhóm đã rời |
| Bình chọn và tìm kiếm | Xác nhận trên tài khoản thật và tìm kiếm toàn bộ tin nhắn |
| Tích hợp Linux | Khay hệ thống, thông báo sau khi thoát hẳn, chụp màn hình và kiểm tra trên nhiều môi trường desktop |
| Đăng nhập và mã hóa | Đăng nhập số điện thoại và nhắn tin Signal/E2EE trong bản sử dụng thực tế |
| Phân phối | Kho `apt`/`dnf` và cập nhật tự động (đã có gói `.deb`/`.rpm` cài thủ công), nhập bản sao lưu/lịch sử |

Chưa hỗ trợ gọi thoại/video. Nội dung có cơ chế mã hóa chưa được hỗ trợ sẽ không bị xử lý như văn bản thông thường. Thẻ chia sẻ, bình chọn và các mẫu OA còn lại vẫn cần kiểm tra bằng tài khoản thực; bộ dữ liệu kiểm thử không chứng minh ứng dụng hỗ trợ mọi mẫu thẻ hay đã hoàn thiện toàn bộ tính năng.

Đã có kiểm thử nhập liệu/hiển thị trên X11 và bộ tích hợp IME. Độ rõ của chữ, tích hợp cửa sổ và hoạt động của bộ gõ trên Wayland native vẫn cần xác nhận trên desktop thực tế. Kết quả kiểm thử cục bộ không bảo đảm tương thích với mọi trình quản lý cửa sổ hay bộ gõ.

## Hồ sơ dữ liệu và quyền riêng tư

Ứng dụng lưu dữ liệu, cấu hình và bộ nhớ đệm trong các thư mục XDG tương ứng, dưới `zalo-rust/profiles/<name>`. Tên hồ sơ mặc định:

| Chế độ | Hồ sơ |
| --- | --- |
| `--demo` | `rust-demo` |
| `--live` | `rust-live` |
| Không có hai cờ trên | `rust-pilot` |

Dùng `--profile-root` và `--profile` để chọn vị trí/tên hồ sơ, hoặc đặt `ZALO_RUST_PROFILE_ROOT` và `ZALO_RUST_PROFILE` khi dùng script chạy ứng dụng. Cờ dòng lệnh được ưu tiên. Khi phát triển, hãy dùng hồ sơ thử nghiệm riêng; không chia sẻ thông tin đăng nhập, tệp phiên hay cơ sở dữ liệu tin nhắn.

PIN và giá trị băm dùng để xác minh PIN chỉ được giữ trong bộ nhớ khi ứng dụng chạy, không lưu bền vững vào hồ sơ. Cơ chế khóa hội thoại kiểm soát việc hiển thị; **PIN không mã hóa cơ sở dữ liệu SQLite**.

Quá trình nâng cấp cấu trúc cơ sở dữ liệu SQLite giữ lại dữ liệu cũ được hỗ trợ. Tệp thực thi cũ có thể không đọc được cấu trúc dữ liệu mới; thay tệp thực thi không đồng nghĩa với hạ phiên bản cơ sở dữ liệu. Ứng dụng chưa tự nhập lịch sử từ ứng dụng desktop đang có.

Bản mã nguồn đang phát triển dùng schema 36. Schema 34 bổ sung dữ liệu xác minh tệp nguồn và trạng thái chuyển tiếp tệp; schema 35 bảo vệ định dạng có `params.fileId`, còn schema 36 bảo vệ định dạng chuyển tiếp tệp đến nhóm khỏi bộ kiểm tra của bản cũ. Schema 36 không đổi cấu trúc bảng. Nâng cấp giữ lịch sử và trạng thái gửi đang chờ, không tự mở quyền chuyển tiếp cho tệp cũ thiếu bằng chứng hoặc từng bị từ chối. Khi hồ sơ đã nâng cấp, tệp thực thi dùng schema cũ sẽ từ chối mở hồ sơ đó.

### Chẩn đoán lỗi

Xem các khả năng đã biên dịch và tìm đường dẫn nhật ký của hồ sơ live mà không khởi động đăng nhập hay ghi dữ liệu hồ sơ:

```bash
./rust-client/target/release/zalo-rust --doctor --profile rust-live
```

Ứng dụng tự ghi nhật ký cấu trúc tại `diagnostics/native.log` trong thư mục bộ nhớ đệm của hồ sơ; nhật ký được xoay vòng và giới hạn dung lượng. Terminal và kết quả `--doctor` cho biết đường dẫn cụ thể. Khi tái hiện lỗi kết nối, có thể bổ sung thông tin giao thức có giới hạn:

```bash
./rust-client/target/release/zalo-rust --live --debug-log
```

Nhật ký không ghi nội dung tin nhắn, mã định danh tài khoản, URL, cookie, thông tin đăng nhập hay phản hồi thô từ máy chủ. Kiểm tra lại báo cáo trước khi chia sẻ. Khi gặp lỗi kết nối, hãy dựa vào giai đoạn/nhóm lỗi trong chẩn đoán; không cần xóa hồ sơ như một bước xử lý thông thường.

## Phát triển và kiểm thử

Chạy bộ kiểm tra mặc định từ thư mục gốc:

```bash
./scripts/rust/check.sh
```

Lệnh này kiểm tra định dạng, các bài kiểm thử Rust/Python, Clippy, giới hạn phụ thuộc và các chế độ dòng lệnh không cần giao diện. Để kiểm tra tích hợp các tính năng tùy chọn:

```bash
(
  cd rust-client
  cargo test --locked --offline --all-features
  cargo clippy --locked --offline --all-targets --all-features -- -D warnings
)
```

Kiểm thử giao thức cần lệnh `openssl` và quyền mở socket trên địa chỉ loopback cục bộ. Để kiểm tra nhanh bản release live với hồ sơ và dữ liệu giả lập riêng:

```bash
./scripts/rust/build.sh --offline --features live
python3 scripts/rust/smoke-release.py --expect-live
```

Chạy khối lệnh trên từ thư mục gốc. Kiểm tra release không đăng nhập tài khoản thực. Giao diện, IME và hoạt động với tài khoản thực cần được kiểm tra riêng; [hướng dẫn kiểm chứng](rust-client/VALIDATION.md) ghi lại quy trình và giới hạn của từng loại kiểm tra. `package.json` ở thư mục gốc không phải điểm bắt đầu để biên dịch hay kiểm thử ứng dụng Rust.

## Cấu trúc dự án

| Đường dẫn | Nội dung |
| --- | --- |
| `rust-client/src/` | Mô hình dữ liệu, lưu trữ SQLite, tác vụ nền, giao thức, hồ sơ và giao diện native |
| `rust-client/src/ui/` | Đăng nhập, hội thoại, nội dung đa phương tiện, cài đặt và thành phần giao diện dùng chung |
| `rust-client/examples/` | Công cụ đo hiệu năng và lưu trữ với dữ liệu giả lập |
| `scripts/rust/` | Script biên dịch/chạy/kiểm tra, trình cài desktop, đóng gói `.deb`/`.rpm` (`package.sh`) và kiểm thử công cụ |
| `rust-client/vendor/egui-winit/` | Các thay đổi tích hợp IME trên Linux của phiên bản đang cố định |
| `pc-dist/` | Phông chữ, biểu tượng, giao diện Zalo và các bundle tham chiếu giao thức có sẵn |

Xử lý mạng, truy cập dữ liệu và giải mã ảnh phải chạy ngoài luồng dựng giao diện. Giữ giới hạn hàng đợi/bộ nhớ đệm, tách đúng phạm vi tài khoản/hội thoại và loại bỏ kết quả bất đồng bộ đã lỗi thời. Xem [kiến trúc](rust-client/ARCHITECTURE.md) để hiểu cách tổ chức ứng dụng.

## Đóng góp và tài liệu

Đọc [hướng dẫn của kho mã](AGENTS.md) trước khi đóng góp. Mô tả hành vi thay đổi, cách đã kiểm tra và đính kèm ảnh chụp nếu sửa giao diện. Phần giao diện native tuân theo [thiết kế UI](rust-client/UI_DESIGN.md) và [quy tắc cho agent UI](rust-client/src/ui/AGENTS.md), bao gồm bộ màu/biểu tượng hiện có và kích thước nhất quán.

- [Kiến trúc](rust-client/ARCHITECTURE.md): ranh giới các thành phần, tác vụ nền và lưu trữ.
- [Đối chiếu tính năng](rust-client/FEATURE_PARITY.md): phần đã làm, phần còn thiếu và tiêu chí xác nhận.
- [Giao diện và theme](rust-client/UI_THEME.md): các chế độ hiển thị, tài nguyên gốc và phạm vi áp dụng token.
- [Quy ước nội dung đa phương tiện](rust-client/PROTOCOL_MEDIA.md): định dạng hỗ trợ, giải mã và giới hạn tài nguyên.
- [Kiểm chứng](rust-client/VALIDATION.md): lệnh kiểm thử và bằng chứng kiểm tra trên desktop.
- [Tiến độ phát triển](rust-client/MIGRATION_STATUS.md): các mốc triển khai và lịch sử kiểm chứng.
- [Nhật ký thay đổi](rust-client/CHANGELOG.md) và [ghi chú 2.0.6](changelogs/RELEASE-v2.0.6.md).
- [Hướng dẫn áp dụng thiết kế mới](rust-client/UI_REDESIGN_GUIDE.md): màu, kích thước và các điểm lệch có chủ ý so với bản thiết kế.

Thương hiệu Zalo và tài nguyên đi kèm thuộc về chủ sở hữu tương ứng. Việc tích hợp không thể hiện sự liên kết hay bảo chứng; mã bên thứ ba giữ nguyên các thông báo bản quyền/giấy phép của mình.

Gửi lỗi có thể tái hiện hoặc đề xuất cải tiến tại [GitHub Issues](https://github.com/dungnd90tn/Zalo-For-Linux/issues). Khi báo lỗi, cung cấp phiên bản ứng dụng, môi trường desktop, X11/Wayland, các bước tái hiện và thông tin chẩn đoán đã loại bỏ dữ liệu nhạy cảm nếu có.
