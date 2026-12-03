# Kế hoạch Zalo Native 2.0.5

Mục tiêu của 2.0.5 là hoàn thiện các thao tác thường dùng trong cuộc trò chuyện. Kết quả kiểm thử theo từng luồng nằm trong [VALIDATION.md](VALIDATION.md). Danh sách tính năng dài hạn nằm trong [FEATURE_PARITY.md](FEATURE_PARITY.md).

## Thứ tự triển khai

| Ưu tiên | Hạng mục | Tiêu chí hoàn thành |
| --- | --- | --- |
| 1 | Sticker | Gửi từ bộ mặc định trong chat cá nhân và nhóm thường. Tìm và gửi sticker thường từ kết quả danh mục tương thích. Xác nhận đúng hình, đúng hội thoại và giữ bản nháp khi mất kết nối. |
| 2 | Cảm xúc | Thả và gỡ sáu cảm xúc trên tin văn bản đủ điều kiện. Kiểm tra số lượt sau khi nhận lại cùng sự kiện, mở lại app và cập nhật từ thiết bị khác. |
| 3 | Thao tác theo lô | Chọn nhiều tin ngay từ menu và sao chép nội dung theo thứ tự hiển thị. Thoát chế độ chọn bằng bàn phím và khi chuyển hội thoại. |
| 4 | Kiểm thử phát hành | Chạy lại các luồng bên dưới trên bản build đóng gói, rồi chốt phiên bản và ghi chú phát hành. |

Ba hạng mục đầu đã có trong bản thử `2.0.5-2` và qua kiểm thử tổng hợp. Người dùng xác nhận gửi sticker và thả/gỡ cảm xúc hoạt động giữa Linux và điện thoại. [Ghi chú 2.0.5](../changelogs/RELEASE-v2.0.5.md) tóm tắt các tính năng và cách nâng cấp.

## Kiểm thử trước khi phát hành

- Đăng nhập bằng QR, khởi động lại với phiên đã lưu, thử mất và hồi phục kết nối. Kiểm tra hội thoại ẩn sau khi mở và khóa lại bằng PIN.
- X11 và Wayland đã qua thử Enter và nút gửi của chế độ demo với x-unikey bật/tắt trên gói 2.0.5-2. Wayland cần Enter lần hai nếu lần đầu vừa chốt chữ đang soạn. Trên tài khoản thử, tiếp tục kiểm tra trả lời, gửi tệp/ảnh, thông báo, chuyển tiếp, thu hồi và thao tác nhóm.
- Kiểm tra riêng tìm sticker, chat cá nhân và nhóm thường, mất xác nhận gửi, và lấy bù cảm xúc được thêm/gỡ lúc Linux ngoại tuyến. Lượt xác nhận nhanh trên tài khoản thật chưa ghi kết quả theo từng tình huống này.
- Đã thử nâng cấp `.deb` từ `2.0.4-3` lên `2.0.5-1`, rồi lên `2.0.5-2` trên Ubuntu 20.04. Gói `2.0.5-2` qua thử cài/gỡ trên Ubuntu 22.04/24.04, Debian 12, Fedora 42 và AlmaLinux 9. Workflow lấy số gói `-2` từ `Cargo.toml`. Thẻ phát hành sẽ khớp phiên bản Native khi chốt kiểm thử trên tài khoản thực.

## Sau 2.0.5

- Đã triển khai thu hồi ảnh và tệp có xác nhận gửi từ Linux, theo từng tin hoặc từng ảnh trong album. Cần đối chiếu kết quả trên Linux và điện thoại bằng tài khoản thử, trong chat cá nhân và nhóm.
- Đã thêm xem chi tiết bình chọn trong nhóm thường. Cần đối chiếu số phiếu giữa Linux và điện thoại cho bình chọn công khai, ẩn danh và ẩn kết quả trước khi tham gia.
- Đã triển khai bỏ phiếu lần đầu trong bình chọn đang mở, gồm cả chế độ chọn một và nhiều phương án. Đã thêm đổi và rút phiếu khi bình chọn công khai kết quả, cùng khả năng bỏ phiếu lại sau khi xác nhận rút. Cần đối chiếu các lựa chọn và kết quả trên Linux và điện thoại bằng tài khoản thử.
- Đã mở rộng chuyển tiếp tin văn bản từ chat cá nhân đến nhóm thường dưới 100 thành viên. Cần đối chiếu trên tài khoản thử, gồm một lượt chọn cả bạn bè và nhóm.
- Đã thêm tin văn bản gốc từ nhóm thường dưới 100 thành viên vào luồng chuyển tiếp. Cần xác nhận các trường hợp nhóm nguồn khóa gửi, người dùng đã rời nhóm và chọn cả đích cá nhân lẫn nhóm trên thiết bị thật.
- Đã thêm **Nhắc tất cả · @All** từ bộ chọn nhắc tên. Cần đối chiếu hiển thị và thông báo trên thiết bị thứ hai với tài khoản thử, gồm cả nhóm vượt giới hạn được phép.

Nhánh `v2.0.6` đã có nhắc tên và ghim tin văn bản trong nhóm thường, chuyển tiếp tin văn bản cá nhân đến tối đa 10 bạn bè, thu hồi tin văn bản của mình trong nhóm thường, duyệt bộ sticker khi phiên trả danh mục trực tiếp, tải từng trang tin văn bản cũ trong nhóm đủ điều kiện và gửi ảnh gốc JPEG trong chat riêng hoặc nhóm khi tài khoản có quyền Zalo Cloud. Nhánh này cũng gửi album từ 2 đến 6 ảnh HD và hiển thị các ảnh thuộc album trong khung chat. Cần xác nhận các luồng này trên tài khoản thử. Nhánh này cũng hỗ trợ thu, nghe lại và gửi tin thoại thường. Cần thử micro, loa và nhận tin thoại trên điện thoại trước khi chốt bản phát hành. Đã thêm xóa một tin văn bản ở phía mình, có xác nhận phạm vi và giữ dấu xóa khi tải lại lịch sử. Đã nối chiều nhận thao tác xóa tin văn bản từ thiết bị khác. Cần kiểm tra cả hai chiều trên tài khoản thử.


## Tiến độ migrate sau 2.0.6

- Đã triển khai tạo bình chọn, thời hạn tùy chọn, thêm phương án, đổi/rút phiếu, đóng và yêu cầu ghim khi tạo. Các thao tác cần xác nhận trên tài khoản thật.
- Đã thêm xem ảnh gốc trong ứng dụng ở chế độ vừa khung/100%, có giới hạn kích thước và hủy tải.
- Đã triển khai tạo nhóm thường từ 2–10 bạn bè trong danh bạ đã đồng bộ. Cần thử tạo đầy đủ/một phần, cập nhật danh bạ và mở nhóm trên Linux cùng điện thoại.
- Đã triển khai chọn/kéo thả 2–10 tệp thường, tối đa 100 MiB mỗi tệp. Gửi tuần tự qua luồng FILE hiện có, chờ ACK riêng và lưu xác nhận từng tệp; dừng phần còn lại khi hủy, lỗi hoặc chưa rõ kết quả. Sau lỗi hoặc hủy đã xác định chưa gửi, nút **Gửi tệp** chỉ gửi tiếp phần chắc chắn chưa gửi và bỏ qua phần đã xác nhận. Khi có kết quả chưa rõ hoặc đang chờ lưu xác nhận, **Giữ tệp chưa gửi** bỏ các tệp đã nhận/chưa rõ khỏi danh sách để người dùng chủ động gửi tiếp phần chắc chắn chưa gửi, kể cả khi chỉ còn một tệp. Tệp đã xác nhận hoặc chưa rõ kết quả không được tự gửi lại. Bản nháp chữ giữ riêng; danh sách tệp chỉ nằm trong RAM, không tự phục hồi hoặc tiếp tục sau khi mở lại. Cần xác nhận kết quả trên Linux và điện thoại bằng tài khoản thử.
- Đã triển khai bước đầu chuyển tiếp một ảnh JPEG tĩnh tối đa 5 MiB từ chat riêng đến một người bạn hoặc một nhóm thường dưới 100 thành viên. Nhóm nhận cần được xác minh lại thành viên, quyền gửi, visibility và trạng thái mã hóa trước khi tải nguồn, trước upload và ngay trước dispatch. Worker tải ảnh, chuẩn bị JPEG HD và tải lên lại trước khi gọi FILE single-forward. Nguồn cần bằng chứng xác thực `TTL=0` và định danh gốc; ảnh cũ thiếu bằng chứng chờ Zalo trả lại tin gốc, không được mở quyền mặc định. Chưa hỗ trợ nguồn ảnh từ nhóm, nhiều đích, album, nhiều ảnh, chế độ ảnh gốc, E2EE hoặc thuộc tính trình bày bổ sung. Mở rộng đích nhóm dùng lại schema 33, không nâng schema. Ledger giữ kết quả chưa rõ qua lần mở lại để chặn gửi trùng, tách riêng khỏi chuyển tiếp văn bản. Đã kiểm chứng nâng schema 32→33 bằng binary cũ, giữ lịch sử tổng hợp và kiểm tra bản cũ từ chối mở hồ sơ mới. Cần xác nhận luồng chuyển tiếp trên tài khoản thực.
- Đã triển khai chuyển tiếp một tệp thường tối đa 100 MiB từ chat riêng đến một bạn bè hoặc một nhóm thường dưới 100 thành viên. Worker kiểm tra định danh, TTL và trạng thái mã hóa, tải theo luồng vào snapshot riêng, đối chiếu kích thước/MD5 rồi tải lên lại trước khi gọi FILE single-forward. Nhóm nhận cần được xác minh mới về thành viên, quyền gửi và visibility trước khi tải nguồn, trước upload và ngay trước dispatch. Schema 34 lưu bằng chứng nguồn và lượt chuyển tiếp riêng, giữ kết quả chưa rõ qua lần mở lại; schema 36 bảo vệ định dạng intent đến nhóm khỏi binary cũ, không đổi cấu trúc bảng. Không mở quyền mặc định cho tệp cũ thiếu dữ liệu hoặc từng bị từ chối; tệp do Linux gửi có xác nhận dương và metadata khớp chính xác có thể dùng bằng chứng đã lưu. Chưa hỗ trợ nguồn từ nhóm, nhiều đích, thư mục, cloud/E2EE, thumbnail, `checksumSha` không rỗng, metadata mở rộng hoặc đổi liên kết hết hạn. Kiểm thử tập trung FILE, ảnh và UI đã đạt; cần xác nhận trên tài khoản thật.
- Đã đối chiếu và mở rộng tệp nguồn có `fileId` hợp lệ bằng oracle từ luồng gốc: ID ở cấp ngoài không đi vào nội dung chuyển tiếp, còn `params.fileId` giữ nguyên kiểu và giá trị nguồn trong yêu cầu gửi. Echo chỉ được đối chiếu với ID nguồn đã ràng buộc hoặc ID upload mới, không chấp nhận ID tùy ý. Schema 35 chặn bản cũ đọc định dạng intent mới; không đổi cấu trúc bảng hoặc mở lại bằng chứng từng bị từ chối. Kiểm thử FILE tập trung đã đạt; vẫn cần xác nhận các mẫu thực tế trên Linux và điện thoại.
- Ưu tiên tiếp theo là chuyển tiếp tệp đến nhiều đích sau khi đối chiếu riêng hợp đồng gửi, quyền từng đích và cách giữ kết quả chưa rõ để tránh gửi trùng. Sau đó tiếp tục chuyển tiếp ảnh từ nhóm hoặc nhiều ảnh/nhiều đích, lịch sử chat riêng và các thao tác quản trị nhóm. Các loại media ngoài phạm vi đã làm cần hợp đồng nguồn, tài nguyên và ACK riêng; không mở bằng cách thêm loại media vào giao thức chuyển tiếp văn bản. Theo dõi phạm vi và bằng chứng tại `FEATURE_PARITY.md` và `VALIDATION.md`.
