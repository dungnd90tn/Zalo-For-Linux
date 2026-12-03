# Thiết kế UI native Zalo

## Mục đích và phạm vi

Tham chiếu cho agent sửa UI Rust: theo bản thiết kế lại đã được duyệt (xem [UI_REDESIGN_GUIDE.md](UI_REDESIGN_GUIDE.md)), đúng logic và phản hồi nhanh. “Hiện tại” mô tả mã nguồn, vẫn là diện mạo Zalo gốc cho tới khi được migrate; “Yêu cầu” là điều kiện chấp nhận, không chứng nhận tính năng hoàn tất. Màu, số đo bố cục và trạng thái control mục tiêu nằm trong guide; khi guide và các bảng “Hiện tại” bên dưới khác nhau, guide là đích, bảng là hiện trạng.

Client dùng egui/eframe native, không WebView/Electron. Không sao chép mã hoặc tài sản từ client Rust khác. Mục tiêu vẫn là tương đương bản Electron Linux đang hoạt động; preview chưa đạt đầy đủ. Theo dõi khoảng trống tại [FEATURE_PARITY.md](FEATURE_PARITY.md).

## Nguồn chuẩn và theme

[UI_THEME.md](UI_THEME.md) là nguồn đối chiếu theme, selector CSS và provenance tài sản; [ARCHITECTURE.md](ARCHITECTURE.md) quy định kiến trúc. Áp dụng tại [visuals.rs](src/ui/visuals.rs). Bảng dưới là giá trị Light **hiện tại** (thiết kế đã duyệt, đặt trong [redesign.rs](src/theme/redesign.rs)); giá trị Dark và toàn bộ ánh xạ vai trò nằm ở bảng token trong [UI_REDESIGN_GUIDE.md](UI_REDESIGN_GUIDE.md). Catalog token gốc vẫn là nguồn đối chiếu cho token không có trong guide: kiểm tra nguồn thay vì tự chọn màu gần giống.

| Vai trò | Giá trị Light |
| --- | --- |
| Thanh điều hướng / mục chọn | `#0A2540` / `#1B3A5C` |
| Nút chính, bong bóng gửi | `#0068FF` |
| Chữ chính / phụ | `#121826` / `#5B6577` |
| Placeholder / disabled | `#6E7789` / `#8B96A7` |
| Nền chat / nền trắng | `#F3F5F9` / `#FFFFFF` |
| Vùng chọn / hover | `#E8F1FF` / `#F3F5F9` |
| Viền | `#E3E8F0` (đặc, không alpha) |

Font Segoe UI regular/Semibold/Bold và hai icon font gốc khởi tạo một lần; metadata 12, body/button 14, nội dung chat 15, heading 18, tiêu đề modal 16 đơn vị logic egui. Không dùng chữ phụ 9–11,5 để tiết kiệm chỗ. Catalog giữ toàn bộ token và 1.034 glyph/alias đã kiểm cmap; raster chỉ khi dùng. [Kiểm kê](UI_ASSET_INVENTORY.md) phân biệt nguồn đầy đủ với thành phần native.

Bấm bánh răng mở menu; chọn “Thiết lập giao diện” để mở Sáng/Tối/Hệ thống/Tùy chỉnh, lưu riêng trong profile bằng worker. Khi đã đăng nhập, mục “Đăng xuất” riêng chỉ mở hộp xác nhận; Hủy giữ phiên và bản nháp. Màn đăng nhập chỉ có mục giao diện. System theo tín hiệu egui/winit; thiếu tín hiệu dùng Light, chưa xác nhận mọi desktop Linux. Custom kế thừa Light, ghi đè màu/reset; gradient hai điểm màu hỗ trợ nền chat, rail và surface. Token/editor và danh mục icon nằm trong Nâng cao, đóng mặc định; không tự bật tính năng chưa hỗ trợ. Nút Sáng/Tối trên rail (nhãn chữ vì chưa có glyph gốc) chỉ đảo Sáng↔Tối và lưu qua cùng worker; System và Tùy chỉnh vẫn chọn trong Cài đặt.

## Bố cục và thành phần

Hiện tại, [ui.rs](src/ui.rs) tổ chức rail, danh sách và khung chat theo bản thiết kế đã duyệt. Rail rộng 68 với nút bo tròn 48; danh sách mặc định 344, kéo được trong khoảng 280–420, hàng hội thoại cao 72, ô tìm kiếm và chip lọc cao 44; header chat cao 76.

Dưới chiều rộng 940, danh sách/danh bạ chuyển thành màn riêng; nút quay lại giữ hội thoại và bản nháp. Vùng nội dung cửa sổ mặc định 1280×720 đơn vị logic (16:9), tối thiểu 640×480. Composer là một thẻ bo 16 (thanh công cụ 44 phía trên, ô soạn và nút gửi 72×44 phía dưới), vùng cấp phát mặc định cao 136; chỉ tăng lên 168 khi bản nháp có ít nhất ba dòng phân cách bằng Enter, cửa sổ không ở chế độ compact và chiều cao còn lại từ 340. Nội dung dài cuộn trong editor; Enter gửi ngoài IME composition, Ctrl+Enter (hoặc Shift+Enter) xuống dòng. Kích thước này theo bản thiết kế lại; thanh công cụ và vùng nhập vẫn co theo nội dung.

Cả hàng hội thoại nhận click, gồm avatar, tên, giờ, preview và khoảng trống; text vẽ trong cùng hitbox, không tạo widget con giành pointer. ID tương tác gắn tài khoản/thread. Bong bóng text đo nội dung, tên người gửi và trạng thái để ôm tin ngắn; giới hạn xuống dòng vẫn dành đủ chỗ cho padding và avatar, không ép mọi tin gửi rộng tối đa.

Tin văn bản có thời hạn hiển thị nhãn “Tin nhắn tự xóa” trong bong bóng. Danh sách hội thoại chỉ dùng nhãn này làm bản xem trước. Khung chat ẩn tin khi hết hạn và đóng menu của tin còn mở. Nội dung không xuất hiện trong kết quả tìm kiếm hoặc thông báo desktop.

Thông tin hội thoại nằm ở sidebar phải rộng 344 khi còn đủ ít nhất 360 cho chat. Nội dung gồm: avatar, tên và loại hội thoại; hàng hành động nhanh (Tắt thông báo và Ghim luôn tắt kèm lý do vì cài đặt đó nằm trên máy chủ Zalo; chỉ "Sao chép tên" hoạt động); số tin nhắn và khoảng thời gian đã lưu; và ba tab Ảnh / Tệp / Liên kết liệt kê tối đa 50 mục gần nhất từ lịch sử đã lưu, kèm tổng số. Dữ liệu do worker đọc từ SQLite (`conversation_overview`), tuân theo cùng cơ chế che hội thoại ẩn như trang tin nhắn và gắn với thế hệ chọn hội thoại; hàng chỉ mở liên kết http(s) đã kiểm tra khi người dùng bấm. Khi hẹp, trang thông tin thay khung chat; quay lại giữ đúng hội thoại/bản nháp. Nội dung chỉ dùng dữ liệu đã lưu, đóng khi đổi tài khoản/thread; không dựng nút thao tác chưa được nối.

Thông tin nhóm có mục “Thành viên” cho nhóm thường tối đa 100 người. Danh sách lấy theo quyền hiện tại, tối đa 50 người mỗi trang. Khi nhóm giới hạn quyền, người xem chỉ thấy các thành viên được phép. Không có tên xác minh thì dùng nhãn trung tính. Kết quả đến muộn từ hội thoại hoặc phiên khác không mở lại hộp thoại.

Mục “Mời thành viên” chọn một bạn bè từ danh sách tìm theo tên có tối đa 25 kết quả. Zalo tiếp nhận yêu cầu, chờ duyệt, lời mời đã gửi và đã là thành viên có thông báo riêng. Danh sách chỉ cập nhật thành viên khi máy chủ xác nhận họ có mặt. “Rời nhóm” có hộp thoại xác nhận. Rời nhóm thành công chuyển hội thoại sang chỉ đọc và giữ nguyên lịch sử, bản nháp. Kết quả chưa rõ được báo riêng và vẫn chặn gửi lại sau khi mở ứng dụng. Trong thời gian chưa rõ trạng thái rời nhóm, ứng dụng giữ lịch sử và bản nháp, tạm dừng thao tác gửi. Trưởng nhóm chưa thể rời bằng luồng này.

Resize/maximize cùng DPI chỉ tăng vùng đọc, không nhân cỡ chữ hay chiều rộng rail/list/sidebar, chiều cao header hoặc hitbox. Ảnh/sticker giữ tỉ lệ, có giới hạn kích thước và không phóng vượt số pixel nguồn; viewer căn ảnh giữa hai chiều trong khung tối đa 740×540, chỉ thu nhỏ khi cửa sổ thiếu chỗ; chú thích cuộn riêng để liên kết ảnh gốc vẫn tới được. Khi DPI màn hình đổi, toolkit raster lại font theo mật độ pixel thật; không ép zoom/DPI toàn ứng dụng hoặc kéo giãn bitmap.

Modal dùng `dialog.rs`: curtain theo token, header cao 56, tiêu đề 16, glyph đóng 24 trong hitbox 44, viền bo 16, body cuộn có padding 14×16. Footer là hàng nút cao 44 cộng padding, không kéo giãn theo chiều cao cửa sổ. Khi modal mở, chặn cả pointer, phím tắt và dispatch nền; đóng modal chỉ khôi phục focus khi tài khoản/thread/generation còn khớp. Settings, mở hội thoại, đăng xuất, kiểm tra gửi và thông tin ứng dụng dùng cùng quy tắc. Popup avatar/bánh răng cũng chặn thao tác nền; Escape, bấm ngoài hoặc bấm lại nút neo để đóng. Vị trí popup bám nút neo khi resize; đổi tài khoản, thế hệ đăng nhập hoặc hội thoại hủy popup và không khôi phục focus sang scope khác.

Trong nhóm thường, biểu tượng bình chọn trên thanh soạn mở hộp thoại riêng với câu hỏi, 2–30 phương án và các tùy chọn chọn nhiều, ẩn danh, ẩn kết quả trước khi bỏ phiếu. Nội dung cuộn khi thiếu chỗ, nút tạo và đóng luôn ở footer. Mục thời hạn có bốn mốc nhanh và mục **Ngày giờ tùy chọn**. Chọn mục này sẽ cuộn đến hai ô nhập ngày và giờ theo múi giờ thiết bị. Mốc đã qua hoặc ngày giờ không hợp lệ làm nút tạo tắt. Escape hoặc Đóng giữ nội dung đang nhập khi tài khoản, nhóm và trạng thái riêng tư còn khớp. Khi chưa rõ kết quả gửi, hộp thoại chỉ cho xem lại nội dung để người dùng kiểm tra tin nhắn trong nhóm.

| Thành phần | Nơi sửa chính |
| --- | --- |
| Đăng nhập, QR, thử lại | [login.rs](src/ui/login.rs), [live.rs](src/ui/live.rs) |
| Danh bạ, nhóm, phân trang | [directory.rs](src/ui/directory.rs) |
| Thành viên, mời và rời nhóm | [group_members.rs](src/ui/group_members.rs), [group_actions.rs](src/ui/group_actions.rs) |
| Tạo bình chọn và bỏ phiếu | [poll_create.rs](src/ui/poll_create.rs), [polls.rs](src/ui/polls.rs) |
| Tên người gửi | [senders.rs](src/ui/senders.rs) |
| Avatar tài khoản, liên hệ và nhóm | [avatars.rs](src/ui/avatars.rs) |
| Chưa đọc, trạng thái tin gửi, tùy chọn thông báo | [attention.rs](src/ui/attention.rs) |
| Lượt gửi chưa rõ kết quả | [delivery.rs](src/ui/delivery.rs) |
| Chọn tệp, gửi một/nhiều tệp | [attachments.rs](src/ui/attachments.rs), [file_uploads.rs](src/ui/file_uploads.rs), [file_batches.rs](src/ui/file_batches.rs) |
| Nhận và gửi nhãn dán | [stickers.rs](src/ui/stickers.rs), [sticker_picker.rs](src/ui/sticker_picker.rs) |
| Cảm xúc tin nhắn | [reactions.rs](src/ui/reactions.rs), [message_actions.rs](src/ui/message_actions.rs) |
| Chọn nhiều tin nhắn | [message_selection.rs](src/ui/message_selection.rs) |
| Ảnh, thẻ OA và viewer | [media.rs](src/ui/media.rs), [worker ảnh](src/app/media.rs) |

Yêu cầu: tiêu đề dài phải rút gọn, có thể xem tên đầy đủ qua hover; nội dung tin vẫn xuống dòng. Composer và nút gửi không tràn khi resize. Control phải thực hiện hành vi đã nối hoặc thực sự disabled kèm giải thích; không tạo biểu tượng bấm được nhưng không làm gì.

## Luồng đăng nhập và kết nối

Hiện tại, mở `--live` tự gửi lệnh startup đến worker. Worker đọc phiên: hợp lệ thì xác minh và mở chat; chưa có phiên thì tạo QR. Chỉ xác nhận hết hiệu lực đăng nhập hoặc yêu cầu đổi danh tính client mới chuyển sang QR mới. Lỗi mạng, HTTP, cấu hình hoặc lưu trữ giữ phiên để thử lại.

Hủy/đăng xuất không tự chạy lại startup trong cửa sổ hiện tại. Generation loại bỏ kết quả cũ. Đăng nhập số điện thoại chưa hỗ trợ; tab hiện chỉ giải thích giới hạn, giữ lần QR đang chạy và cho phép hủy. Nhóm nút dưới QR có khung hữu hạn, căn cùng trục giữa với mã QR; thao tác chuyển tab không bắt đầu một phiên xác thực khác.

Trạng thái Online chỉ đến từ xác thực transport, hiển thị bằng chấm cạnh avatar trên rail; không suy diễn online của từng người. Bấm avatar xem trạng thái, nguyên nhân lỗi an toàn và thao tác kết nối lại/mở hội thoại; phiên hết hạn hướng dẫn đăng xuất qua menu bánh răng. Không đặt banner trạng thái hoặc footer tài khoản/đăng xuất thường trực. Khi Offline và đã xác minh quyền riêng tư trong worker hiện tại, vẫn cho đọc cache được phép, chọn liên hệ và soạn nháp. Lỗi batch lưu dữ liệu tạm dừng transport, giữ lịch sử/cursor và thao tác cục bộ.

## Hội thoại ẩn trên Zalo

Mỗi worker mới phải lấy thành công trạng thái hội thoại ẩn từ Zalo trước khi hiện tên, danh bạ, lịch sử hoặc ảnh. Khi chưa biết hoặc kiểm tra thất bại, chỉ vẽ một workspace trung tính sau rail, cả ở cửa sổ rộng và compact: Checking hiện “Đang xác minh…”, Failed hiện “Chưa xác minh được…”. Avatar giải thích trạng thái và cho thử lại; menu bánh răng vẫn dùng được. Không dùng snapshot cũ để mặc định hiện nội dung khi khởi động lại.

Danh sách thường luôn bỏ hội thoại ẩn, kể cả khi đang mở khóa. Tìm theo tên/ID mới hiện ứng viên chỉ gồm tên công khai và glyph khóa; không preview, giờ hay số chưa đọc. Tên trống/ID thô dùng “Hội thoại ẩn”. Bấm ứng viên hoặc mở ID đã ẩn đều yêu cầu mã PIN Zalo có sẵn: đúng bốn chữ số ASCII, che ký tự, không lưu/log PIN hoặc verifier. Sai PIN không mở; Hủy vô hiệu cả yêu cầu đang chờ.

Xác minh đúng chỉ mở hội thoại đang yêu cầu. Quay lại, đổi hội thoại/danh bạ, đóng worker hoặc hết phiên khóa lại; kết quả cũ không được mở lại nội dung. Xóa cache trình bày khi khóa nhưng giữ nháp, lịch sử thô, cursor và ACK/outbox; ACK tương ứng vẫn giải quyết lượt gửi cũ, không xóa phần sửa mới.

Worker kiểm tra khi khởi động, lấy focus/thử lại và theo chu kỳ khoảng 30 giây sau lần kiểm tra hoàn tất. Thời điểm nhận thay đổi từ điện thoại còn phụ thuộc thời gian HTTP (deadline 15 giây), không bảo đảm cập nhật trong tối đa 30 giây. Refresh cùng policy giữ quyền đang mở; lỗi hoặc policy/PIN thay đổi thu hồi quyền. Policy/lease nằm trong RAM của Rust và SQLite TEMP memory, không ghi vào schema bền vững. Schema hiện tại là 12, gồm projection thẻ tệp, trích dẫn và ledger gửi tệp riêng; policy/PIN không được ghi vào ledger này. PIN chỉ kiểm soát quyền hiển thị trong app, không mã hóa SQLite. Chưa hỗ trợ ẩn/bỏ ẩn, đổi/reset PIN hoặc kênh cập nhật tức thì từ client native.

Kiểm thử synthetic UI và TLS loopback xác minh các nhánh tương tác, scope và storage; không thay thế kiểm chứng hidden/PIN trên tài khoản thật. Nguồn đối chiếu là hidden manager `EFQ6` (`_updateAllDataHidden`/`isKeyPIN`) trong `pc-dist/compact-app-pc.e08d0d44f38873747a6b.js`.

## Tin nhắn và danh tính

Hiện tại, tin đến nằm trái, tin của tài khoản nằm phải. Thời gian/ngày phân tách dùng dữ liệu đã lưu. Tin gửi chỉ hiện “Zalo đã nhận”, “Đã chuyển” hoặc “Đã xem” khi có bằng chứng tương ứng. Nhóm có người đọc hiện “Có người đã xem”. Tin cũ thiếu bằng chứng không có nhãn trạng thái.

Danh sách thường có bộ lọc “Chưa đọc” và huy hiệu số đếm, rút gọn thành “99+” khi vượt 99. Số đếm dùng tin mới đã lưu trên thiết bị này. Tin lịch sử và hội thoại ẩn không tham gia. Việc chọn hội thoại, tải trang hoặc mở kết quả tìm kiếm không tự đánh dấu đã đọc. Luồng vẽ ghi lại tối đa 50 ID tin đến thực sự xuất hiện trong vùng cuộn. Chỉ gửi chúng sang worker khi cửa sổ vẫn có tiêu điểm, trang tin và tài khoản còn khớp, và không có modal hoặc màn hình khác che khung chat.

Menu bánh răng có mục “Thông báo” riêng với giao diện. “Thông báo trên máy tính” bật mặc định; thông báo chỉ hiện “Bạn có tin nhắn mới”. Bật “Xem trước nội dung tin nhắn” nếu muốn kèm đoạn nội dung ngắn. Hai tùy chọn được lưu riêng theo tài khoản qua worker. Khi bấm thông báo trên desktop hỗ trợ thao tác, app kiểm tra lại hội thoại trước khi mở. Dấu đã đọc vẫn chờ khung chat có tiêu điểm và tin được vẽ.

Bấm chuột phải trong bong bóng mở menu thao tác. Mục sao chép dùng văn bản đầy đủ giữ nguyên xuống dòng, chú thích ảnh (tiêu đề và mô tả), tên tệp, hoặc nội dung hiển thị của thẻ/bình chọn; liên kết http(s) hợp lệ từ projection ảnh/tệp/thẻ có mục sao chép riêng. Không sao chép JSON thô, khóa mã hóa, nhãn “[Tin nhắn … chưa được hỗ trợ]” hoặc pixel ảnh. Liên kết tệp mã hóa không được đưa vào menu. Menu chỉ giữ ID tin và scope tài khoản/hội thoại/thế hệ, đọc lại projection hiện có khi vẽ, không tải mạng hoặc đọc SQLite. Đổi tài khoản/hội thoại/trang làm mất tin, đổi thế hệ đăng nhập, khóa chat ẩn hoặc mở modal khác đóng menu. Khi mở, menu chặn composer, dispatch nền và tương tác trong cửa sổ xem ảnh; Tab/Shift+Tab hoặc phím mũi tên lên/xuống chuyển giữa các mục có thể dùng, Enter thực hiện; Escape hoặc bấm ngoài đóng, chỉ khôi phục focus khi scope còn khớp. Menu căn nhãn và biểu tượng bên trái, dùng hàng cao 32 và ô cảm xúc 36×36. Đường ngăn tách cảm xúc và thao tác thu hồi, xóa khỏi các hàng thường. Popup nằm trong cửa sổ ở cả hai kích thước.

Hàng **Xóa chỉ ở phía tôi** hoặc **Xóa trên thiết bị này** ở cuối menu tin văn bản đủ điều kiện. Hộp xác nhận hiển thị phạm vi và phần xem trước của đúng tin. Khi phạm vi thay đổi, mở lại menu để chọn. Kết quả chưa rõ giữ tin đang hiển thị. Khi đã lưu xác nhận xóa từ thiết bị hiện tại hoặc thiết bị khác, ứng dụng gỡ tin và cập nhật phần kết quả tìm kiếm, xem trước tin ghim và trích dẫn liên quan. Phần chữ đang soạn và các kết quả còn lại được giữ. Cập nhật từ thiết bị khác không mở hộp thoại.

Menu tin văn bản thông thường có mục “Trả lời”. Chỉ bật khi đã lưu mã client thật và xác minh loại nguồn được hỗ trợ; tin cũ thiếu mã, tin có TTL/định dạng chưa hỗ trợ, media/thông báo và hội thoại E2EE giữ tắt kèm lý do. Composer hiện người gửi/nội dung trích dẫn theo snapshot có scope; bỏ trích dẫn giữ nguyên phần chữ đã soạn. Nháp trích dẫn đi cùng tài khoản/hội thoại và revision: ACK cũ không xóa phần sửa mới hoặc trích dẫn vừa đổi. Worker đọc lại tin gốc trước gửi; UI không quyết định metadata wire. Bong bóng nhận/gửi hiển thị trích dẫn đã lưu, bố cục lạ có nhãn giới hạn; không đưa JSON gốc lên luồng vẽ. Phạm vi hiện tại chỉ là trả lời văn bản DM/nhóm thông thường, chưa gửi trích dẫn E2EE hoặc media.

Menu tin văn bản thông thường trong chat cá nhân và nhóm đủ điều kiện có mục “Chuyển tiếp”. Hộp thoại tìm theo tên và hiển thị tối đa 25 bạn bè hoặc nhóm đủ điều kiện. Một lượt chọn tối đa 10 người nhận, tính cả bạn bè và nhóm. Kết quả tìm kiếm và trạng thái gửi hiện nhãn “Nhóm” trước tên để phân biệt với bạn bè. Tab “Đã chọn” giữ lựa chọn qua các lượt tìm và cho phép bỏ từng mục. Worker xác minh lại tin gốc và từng đích. Nút “Thử lại” chỉ chọn những lượt đã biết là bị từ chối hoặc chưa gửi. Có thể đóng khi đang chờ và mở lại từ cùng tin nhắn để xem kết quả trong phạm vi hội thoại hiện tại. Bản nháp và hội thoại đang mở được giữ nguyên. Nhóm nguồn và đích phải là nhóm thường đã xác minh có dưới 100 thành viên. Tin nguồn cần dữ liệu gốc đã lưu, có định danh đầy đủ và thuộc kiểm tra quyền riêng tư hiện tại. Đổi trang, rời nhóm hoặc ẩn nguồn sẽ đóng hộp thoại.


Ảnh có luồng **Chuyển tiếp** riêng, dùng lại hộp chọn người nhận nhưng chỉ chọn **một bạn bè hoặc một nhóm thường đủ điều kiện**. Phạm vi hiện tại là một ảnh JPEG tĩnh riêng lẻ đã lưu, nguồn từ chat cá nhân, tối đa 5 MiB cho dữ liệu tải xuống và ảnh tải lên. Nhóm nhận cần dưới 100 thành viên; worker xác minh mới tư cách thành viên, quyền gửi, visibility và trạng thái mã hóa trước khi xử lý và gửi. Chưa chuyển tiếp ảnh nguồn nhóm, album, nhiều người nhận, tệp, ảnh mã hóa, tin tự xóa hoặc nguồn thiếu bằng chứng. Snapshot UI chỉ là điều kiện sơ bộ; worker đọc lại nguồn đã lưu, kiểm tra quyền, CDN, định dạng và giới hạn trước khi gửi. Luồng chuyển tiếp văn bản nhiều đích giữ nguyên.

Đầu hộp thoại ảnh có khung preview 64×64, giữ tỉ lệ và không phóng quá pixel nguồn, kèm nhãn **Ảnh · một người nhận** và chú thích/tên rút gọn. Chỉ dùng thumbnail đã có trong cache khớp tài khoản, hội thoại, tin, URL và thế hệ trang; thiếu cache dùng glyph ảnh gốc, không tự tải khi mở hộp chọn. Hàng người nhận cao 44, căn trái, cả tên và khoảng trống đều nhận click; chọn bạn bè hoặc nhóm khác thay thế lựa chọn cũ. Nhóm có tiền tố **Nhóm ·**, tên dài rút gọn và xem đầy đủ qua hover. Modal, ô tìm và vùng cuộn gắn tài khoản, thế hệ đăng nhập, trang, tin nguồn và loại nguồn; mỗi hàng còn gắn định danh đích, nên thay kết quả giữa nhấn/thả chuột không chọn nhầm, kể cả chat riêng và nhóm trùng ID phía máy chủ. Đổi phạm vi hoặc mất quyền riêng tư đóng giao diện cũ và loại phản hồi cũ.

Tệp có luồng **Chuyển tiếp** riêng trong cùng hộp thoại: một tệp thường tối đa 100 MiB từ chat riêng đến một bạn bè hoặc một nhóm thường đủ điều kiện dưới 100 thành viên. Chọn bạn bè hoặc nhóm khác thay thế đích đã chọn; chưa hỗ trợ tệp nguồn nhóm hoặc nhiều người nhận. Nhóm đích cần được worker xác minh mới tư cách thành viên, quyền gửi, visibility và trạng thái mã hóa trước tải nguồn, trước tải lên và trước gửi. Preview dùng glyph tệp gốc, tên rút gọn có hover và kích thước từ snapshot; không đọc tệp, tải mạng hay thumbnail khi vẽ. Bộ chọn giữ hàng cao 44, click toàn hàng, tiền tố **Nhóm ·**, tab **Đã chọn** và scope tài khoản/đăng nhập/trang/loại nguồn/ID như ảnh. Snapshot chỉ xác định ứng viên; worker còn kiểm tra metadata đầy đủ, bằng chứng nguồn, kích thước/MD5, TTL và quyền riêng tư trước gửi. Thư mục, cloud/E2EE, thumbnail, metadata mở rộng và tệp thiếu bằng chứng giữ ngoài phạm vi; chi tiết tại [hợp đồng tệp](PROTOCOL_FILES.md#forwarding-one-stored-ordinary-file).

Ở cửa sổ compact, chiều cao viewport người nhận giới hạn theo phần thực còn nhìn thấy trong body modal. Dùng cuộn chuột để tới các hàng bị khuất; tab **Đã chọn** hiện riêng đích đã chọn. Kiểm thử UI tổng hợp xác minh cuộn đến hàng đầy đủ, click tên/khoảng trống, thay kết quả giữa nhấn/thả, chọn đúng một đích và giữ bản nháp. Luồng chuyển tiếp tệp tới nhóm chưa được nghiệm thu trên tài khoản thật.

Chỉ nút **Chuyển tiếp (1)** gửi ảnh hoặc tệp; chọn người nhận, Enter hoặc IME commit không gửi. Composer giữ nguyên phần chữ và bản nháp riêng, không biến bản nháp thành chú thích ảnh hay nội dung tệp. Tiến độ phân biệt kiểm tra/tải nguồn, tải lên, chờ xử lý và chờ xác nhận, với nhãn riêng cho ảnh và tệp. **Dừng chuyển tiếp** yêu cầu hủy và vẫn chờ kết quả; đóng hộp thoại không tự hủy lượt đang chạy. Khi media đang xử lý, các lượt gửi tệp/ảnh/album/thoại khác bị khóa và ngược lại; gate hoạt động được giải phóng khi lượt kết thúc hoặc worker đóng. Kết quả đã biết chưa gửi có thể **Thử lại** rõ ràng. **Chưa rõ kết quả** và **Zalo đã nhận · chưa lưu xác nhận** khóa cả gửi lại lẫn **Lượt mới**, hướng dẫn kiểm tra với người nhận. Worker mất kết nối chuyển lượt đang chạy sang chưa rõ kết quả, giữ thông tin nguồn/đích; ledger riêng bảo vệ việc gửi lại, không dùng trạng thái UI làm bằng chứng đã nhận.

Menu của tin văn bản, ảnh và tệp do chính tài khoản gửi có mục “Thu hồi” trong trò chuyện riêng và nhóm thông thường mà tài khoản còn tham gia. Ảnh và tệp cần có xác nhận khớp với lượt gửi đã lưu trên thiết bị. Worker kiểm tra thời hạn do máy chủ cấu hình. Hộp thoại ghi rõ thao tác áp dụng cho tất cả người trong cuộc trò chuyện. Với album, thao tác áp dụng cho ảnh được chọn. Kết quả chưa rõ giữ nguyên tin và chặn gửi lại cùng yêu cầu. Sau khi worker xác nhận và lưu, bong bóng hiện “Tin nhắn đã thu hồi”. Dấu thu hồi là dữ liệu riêng nên nội dung trùng với dòng này không bị nhận nhầm. Tin đã thu hồi bị loại khỏi thao tác sao chép, trả lời và chuyển tiếp. App gỡ ảnh xem trước, trạng thái tải, kết quả tìm kiếm và nội dung xem trước tin ghim khớp với tin. Trích dẫn nháp chỉ bị bỏ khi khớp đúng tin và phần chữ đang soạn được giữ nguyên. Tin thu hồi từ thiết bị khác cập nhật đúng hội thoại khi có bằng chứng đã xác thực. Tin E2EE nằm ngoài phạm vi hiện tại.

Với tin văn bản đủ dữ liệu gốc trong nhóm thông thường, menu có “Ghim tin nhắn” hoặc “Bỏ ghim tin nhắn”. Nhãn lấy từ danh sách đã xác thực. Chỉ bật thao tác khi kết nối, có quyền và máy chủ cho phép. Kết quả chưa rõ giữ trạng thái chờ xác minh và chặn thao tác lại trên cùng tin. Mục “Tin nhắn đã ghim” trong thông tin nhóm có nút cập nhật, danh sách cuộn với hàng 44 và nhãn khi tin chưa có trong lịch sử trên máy. Bấm tin đã lưu đưa khung chat đến đúng tin và đóng panel phủ ở cửa sổ hẹp. Đổi tài khoản, nhóm, trang hoặc quyền riêng tư loại danh sách cũ. Tính năng ghim hội thoại nằm ở nút riêng trong panel.

Tìm tin nhắn trong panel thông tin chỉ đọc lịch sử đã lưu của hội thoại đang chọn. Mỗi trang giữ tối đa 50 kết quả; “Tìm cũ hơn” tiếp tục sau dòng cuối đã quét, kể cả khi lượt quét 20.000 tin chưa thấy kết quả. “Mới nhất” tìm lại từ đầu. Đổi từ khóa phải bấm “Tìm” trước khi tiếp tục trang cũ; đổi hội thoại/tài khoản hoặc khóa lại chat ẩn loại kết quả cũ theo scope hiện hữu. Lỗi tải trang giữ trang trước và mốc tiếp tục để thử lại. Đây không phải tìm kiếm trên máy chủ.

Khi cuộn đến tin cũ nhất đã lưu trong nhóm thông thường đang tham gia, nút “Tải tin cũ từ Zalo” xuất hiện khi máy chủ báo hỗ trợ và có tin đã lưu làm mốc. Worker tải một lượt có giới hạn và lưu trước khi báo kết quả. Khung chat giữ nguyên trang, vị trí cuộn và bản nháp. Chọn “Xem trang trước” để đọc thêm từ lịch sử trên máy. Khi mất kết nối hoặc tải lỗi, lịch sử đã lưu vẫn đọc được. Kết quả đến muộn sau khi đổi tài khoản, trang hoặc chính sách riêng tư không thay đổi khung chat.

Thông báo `webchat` / `msginfo.actionlist` hiển thị văn bản tiếng Việt từ template, tên gợi ý và tiêu đề gốc. Toàn bộ cấu trúc được giữ riêng trong SQLite, kể cả action và trường chưa biết; UI hiện chỉ đọc nội dung, chưa thực thi action hoặc tải URL/ảnh trong thông báo. Không biến object thành JSON thô hay placeholder làm mất dữ liệu, và không dùng sự kiện thông báo để xác nhận tin gửi.

Ảnh nhận có thumbnail, tiêu đề/chú thích và viewer native dùng pixel đã cache. **Xem ảnh gốc** tải và giải mã riêng trên worker sau khi bấm, tối đa 8 MiB, 4096 px mỗi chiều. **Vừa khung** giữ tỉ lệ và không phóng quá pixel nguồn; **100%** dùng một pixel ảnh cho một pixel vật lý, cuộn hai chiều trong khung. Có hủy/thử lại, giữ thumbnail khi đang tải hoặc lỗi. Đóng viewer, đổi scope hoặc thu hồi tin/quyền riêng tư giải phóng ảnh gốc và bỏ kết quả cũ. Nút “Tải ảnh gốc” trên thẻ ảnh/viewer lưu byte gốc từ CDN Zalo, tối đa 100 MiB, có tiến độ, hủy, thử lại và vị trí đã lưu; không ghi đè tệp hoặc dùng thumbnail thay ảnh gốc. Hai nơi dùng chung trạng thái theo tài khoản/hội thoại/tin/URL gốc. Footer viewer cuộn có giới hạn để thao tác vẫn tới được ở cửa sổ nhỏ. Liên kết mở ảnh gốc trong trình duyệt vẫn chỉ chạy khi bấm. Thẻ OA dùng preview tiếng Việt đã đối chiếu nguồn và metadata; mẫu remote chưa biết phải giải thích giới hạn, giữ toàn bộ dữ liệu, không chạy JavaScript/action. History snapshot chỉ chứa projection tối đa 16 KiB; raw content thuộc worker/SQLite. Tham chiếu [PROTOCOL_MEDIA.md](PROTOCOL_MEDIA.md) cho codec/CDN và điều kiện làm giàu placeholder cũ.

`share.file` dùng thẻ tệp với tên, phần mở rộng, dung lượng và glyph gốc. Chỉ liên kết hợp lệ từ tin nhắn mới có thao tác “Mở tệp trong trình duyệt”; không tự tải, thực thi hoặc tạo nút mở giả. Tệp thiếu URL hoặc có khóa mã hóa giải thích giới hạn. Nút “Tải về” chỉ xuất hiện với liên kết CDN hợp lệ và dùng chung worker có giới hạn với tải ảnh gốc; chỉ tải khi bấm, có hủy/thử lại và không ghi đè. Nội dung tin gốc vẫn được lưu; chưa giải mã tệp mã hóa hoặc tiếp tục phần tải dở.

Composer hỗ trợ chọn một tệp thường tối đa 100 MiB trong phiên live, hiện tên/dung lượng, tiến độ và Hủy. Tệp và chữ đã soạn có revision riêng theo tài khoản/hội thoại; ACK đúng yêu cầu chỉ xóa tệp đã gửi, giữ phần chữ và tệp mới chọn. Chữ không tự trở thành caption hoặc được gửi kèm. Hủy trước dispatch là chưa gửi; lỗi sau dispatch có thể chưa rõ kết quả và không tự thử lại. ACK đã nhận nhưng chưa lưu được thẻ có trạng thái riêng để sửa cục bộ, không gửi lại. Chưa hỗ trợ tiếp tục tải dở hoặc gửi tệp mã hóa; control chưa hỗ trợ phải tắt kèm lý do.


Chọn 2–10 tệp từ nút đính kèm hoặc kéo thả nhiều tệp mở hộp thoại **Gửi tệp**. Mỗi tệp tối đa 100 MiB; toàn bộ lựa chọn phải hợp lệ trước khi nhận, không âm thầm lấy tệp đầu tiên. Kéo thả ảnh vẫn đi theo luồng ảnh/album; giữ Shift khi thả để gửi dưới dạng tệp. Hộp thoại hiện người nhận, tên rút gọn có hover đầy đủ, dung lượng và kết quả riêng của từng tệp. Có thể bỏ từng tệp chưa gửi trước khi bấm **Gửi tệp**. Chọn tệp, mở hộp thoại hoặc bấm Enter không gửi danh sách. Phần chữ, trích dẫn và trạng thái bộ gõ của composer được giữ riêng, không trở thành caption.

Khay cao 56 phía trên thanh soạn hiện tổng số tệp và số Zalo đã nhận; bấm toàn bộ khay để mở lại danh sách. Đóng hộp thoại hoặc đổi hội thoại giữ danh sách trong RAM; lượt đã bắt đầu vẫn gắn với người nhận ban đầu. Chỉ một lượt tải tệp/ảnh/album/thoại được hoạt động. **Dừng gửi** yêu cầu dừng lượt hiện tại và các tệp còn lại; khi đã dispatch phải chờ kết quả, không coi thao tác hủy là bằng chứng chưa gửi. Không tự chuyển sang tệp tiếp theo sau lỗi, hủy hoặc kết quả chưa rõ.

Các tệp đã xác nhận được đánh dấu riêng và không nằm trong lượt thử lại. Lỗi đã biết hoặc hủy trước gửi giữ các tệp chưa gửi để người dùng bấm gửi lại rõ ràng, kể cả chỉ còn một tệp. Nếu có tệp **Chưa rõ kết quả** hoặc **Zalo đã nhận · chưa lưu xác nhận**, nút gửi khóa. Người dùng kiểm tra lịch sử trên Zalo rồi chọn **Giữ tệp chưa gửi**: bỏ các dòng đã nhận/chưa rõ khỏi danh sách, chỉ giữ những tệp chắc chắn chưa gửi. Thao tác này không gửi gì; cần bấm **Gửi tệp** lần nữa để gửi phần còn lại. Không gửi lại tệp chưa rõ kết quả chỉ vì chưa thấy trong lịch sử cục bộ.

Danh sách gắn tài khoản, thế hệ đăng nhập và hội thoại; kết quả hộp chọn/phản hồi cũ không được chuyển sang người nhận mới. Tối đa 16 hội thoại giữ danh sách, mỗi danh sách tối đa 10 tham chiếu đường dẫn/metadata; đạt giới hạn thì từ chối lựa chọn mới thay vì bỏ bản nháp cũ. Không giữ byte của cả danh sách trong RAM. Đổi tài khoản/phiên hoặc thu hồi quyền hiển thị riêng tư xóa danh sách tạm; mất worker khi đang gửi chuyển tệp hiện tại sang chưa rõ kết quả và giữ các tệp chưa gửi. Danh sách không được lưu để tự tiếp tục sau khi khởi động lại; người dùng cần chọn lại riêng các tệp chưa gửi. Ledger từng tệp vẫn chịu trách nhiệm về xác nhận bền vững.

Nút ảnh trên thanh soạn và thao tác kéo thả chọn ảnh HD tĩnh. Worker sửa chiều EXIF, bỏ metadata, dùng nền alpha đen và giảm kích thước khi cần. Nguồn tối đa 20 MiB/16 megapixel và JPEG tối đa 2560×2560, 5 MiB, trong giới hạn máy chủ. Nút riêng “Ảnh gốc” cần quyền từ Zalo. Chế độ này nhận JPEG đến 5 MiB và 2560 px mỗi chiều, giữ dữ liệu ảnh theo kích thước gốc và bỏ metadata APP1. JPEG có thông tin xoay/lật không phù hợp có thể đính kèm dưới dạng tệp để giữ toàn bộ byte nguồn.

Cả hai chế độ hiển thị preview từ dữ liệu đã chuẩn bị. Ngân sách lease chung 32 MiB tính cả JPEG và thumbnail. Chú thích và thông tin chuẩn bị có phạm vi tài khoản/hội thoại, gắn với chế độ và phiên bản bản nháp. Tiến độ, Hủy, chưa rõ kết quả và ACK đã nhận nhưng lưu cục bộ lỗi có trạng thái riêng. Chỉ ACK khớp lượt gửi mới xóa ảnh/chú thích liên quan và giữ chỉnh sửa mới. Ảnh động và E2EE nằm ngoài phạm vi gửi ảnh này.

Chọn từ hai ảnh HD trở lên khi phiên cho phép để tạo album. Giới hạn trên lấy từ cấu hình của phiên và giới hạn chuẩn bị của ứng dụng. Khay album cho xem tất cả bản thu nhỏ theo thứ tự chọn và giữ riêng phần chữ đang soạn. Khi Zalo xác nhận một phần hoặc chưa rõ kết quả, ứng dụng giữ cảnh báo để người dùng kiểm tra lịch sử. Trong khung chat, album đủ thành viên liên tiếp trên trang đang mở dùng một tiêu đề và một avatar người gửi. Mỗi ảnh vẫn mở được và giữ menu riêng. Album thiếu ảnh, bị chia qua nhiều trang, bị xen tin khác hoặc có vị trí không khớp hiển thị từng ảnh như bình thường.

Nút micro bắt đầu ghi âm khi phiên Zalo và Linux hỗ trợ. Khay ghi âm hiện thời lượng, nút dừng và nút bỏ. Sau khi dừng, người dùng có thể nghe lại rồi bấm “Gửi thoại”. Phần chữ giữ riêng, Enter trong ô nhập gửi văn bản. Bản ghi đã dừng chỉ giữ trong bộ nhớ cho đúng tài khoản và hội thoại. Đổi hội thoại, mở modal hoặc mất tiêu điểm hủy thu đang dở và dừng phát. Chỉ xác nhận đã lưu khớp lượt gửi mới xóa bản ghi. Khi chưa rõ kết quả, khay yêu cầu kiểm tra lịch sử và khóa nút gửi lại. Tin thoại trong lịch sử hiện thời lượng nếu có và chỉ tải âm thanh khi người dùng bấm phát.

`chat.recommended` dùng thẻ native đọc nội dung chia sẻ. Chỉ liên kết đã đối chiếu nguồn mới mở được trong trình duyệt. `group.poll` dùng glyph bình chọn gốc và hiển thị thông báo hoặc câu hỏi có trong tin. Khi có mã bình chọn đã xác minh trong nhóm đủ điều kiện đang kết nối, chọn **Xem bình chọn** để đọc câu hỏi, các lựa chọn và số phiếu mà Zalo cho xem. Thẻ hiển thị trạng thái ẩn danh và đã đóng khi có dữ liệu. Nếu tải lỗi, chọn **Thử lại**.

Thẻ bình chọn đã tải chi tiết hiện mốc đóng còn hiệu lực theo giờ thiết bị. Khi đến hạn, thẻ giữ phương án và số phiếu đã tải, dừng thao tác bỏ hoặc đổi phiếu và giữ chỉ báo của lượt gửi đang chờ phản hồi.

Với bình chọn đang mở và quyền phù hợp, nút **Đóng bình chọn** mở bước xác nhận ngay trên thẻ. **Hủy** trở về thẻ đang xem. Khi chưa rõ kết quả, thẻ giữ **Cập nhật bình chọn** để đối chiếu với Zalo và khóa yêu cầu đóng tiếp theo cho cùng bình chọn.

Khi bình chọn bật ẩn kết quả, thẻ hiện dòng **Kết quả ẩn với người chưa bỏ phiếu** cho đến khi phản hồi chi tiết từ Zalo xác nhận người xem đã bỏ phiếu. Khi chưa có đủ thông tin về cài đặt, thẻ dùng nhãn chờ số phiếu chung.

Với bình chọn còn mở mà tài khoản chưa tham gia, chọn phương án rồi bấm **Gửi phiếu**. Bình chọn một lựa chọn dùng nút radio. Bình chọn nhiều lựa chọn dùng ô đánh dấu, có thể bỏ dấu trước khi gửi và cần ít nhất một phương án. Thẻ phân biệt phiếu đã xác nhận, lượt tham gia đã xác nhận, phiếu bị từ chối và kết quả chưa rõ. Dùng **Cập nhật bình chọn** để đối chiếu toàn bộ phương án khi kết quả chưa rõ. Chi tiết và lựa chọn chỉ tồn tại trong phạm vi tài khoản, hội thoại, trang và quyền riêng tư hiện tại. Thao tác giữ nguyên bản nháp.

Với bình chọn đang mở và công khai kết quả, chọn **Đổi phiếu** để mở chế độ sửa với các phương án đã bỏ phiếu được chọn sẵn. **Lưu phiếu** chỉ bật khi lựa chọn thay đổi. **Bỏ chọn tất cả** chuyển nút lưu thành **Rút phiếu**. **Hủy** bỏ lựa chọn đang sửa. Khi trạng thái gửi chưa rõ, thẻ khóa thao tác bỏ phiếu và giữ **Cập nhật bình chọn** để đọc lại kết quả.

Tên lấy từ cache danh bạ đúng tài khoản. DM chỉ dùng tiêu đề hội thoại khi thread và người gửi khớp. Nhóm không dùng tên nhóm làm tên thành viên. Chưa biết tên thì hiện “Người gửi”, avatar `?`; không thay tên bằng ID kỹ thuật.

Avatar lấy URL đã đồng bộ cho tài khoản, liên hệ hoặc nhóm khi vị trí tương ứng đang hiển thị; thiếu ảnh dùng chữ viết tắt. Rail, danh sách, header, thông tin hội thoại và bubble cắt ảnh tròn, giữ tỉ lệ; `g:id` và `d:id` khác nhau, ảnh nhóm không thay ảnh thành viên. Metadata dùng lookup có giới hạn, không đọc toàn bộ danh bạ. Tải/giải mã dùng pipeline media ở nền, chỉ từ CDN Zalo, không cookie và không theo redirect; ảnh đầu ra tối đa 256 pixel mỗi chiều. Đổi tài khoản, worker, quyền riêng tư hoặc khóa lại chat ẩn loại cache/kết quả cũ trước khi vẽ; metadata và pixel đều được kiểm scope.

Tra tên dùng snapshot có scope tài khoản/trang/thread và epoch riêng. Chỉ một lookup đang chờ; cập nhật danh bạ được gộp, bỏ câu trả lời cũ và giữ nguyên tin/bản nháp. Không đổi `Message.sender`, ID hoặc điều kiện bảo mật để sửa hiển thị.

## Nhập liệu và khả năng tiếp cận

Toàn vùng nhập của composer nhận focus; nội dung nhiều dòng cuộn bên trong. Enter gửi khi đủ điều kiện; Ctrl+Enter (hoặc Shift+Enter) xuống dòng. Enter không bao giờ chèn dòng mới, và không gửi khi IME đang soạn, trong cùng khung với commit hay khi giữ phím lặp. Bản nháp, cursor/undo và IME gắn với tài khoản/hội thoại, không bị xóa khi đổi theme.

Trong nhóm thường đang kết nối, gõ `@` ở đầu từ để mở danh sách thành viên theo quyền xem. Gõ tên để lọc, rồi bấm tên hoặc dùng ↑/↓ và Enter để chọn. Enter khi đang chốt chữ vẫn dành cho bộ gõ. Tên nhập tay là văn bản thường. Chọn từ danh sách giữ phần chữ xung quanh và gắn đúng thành viên vào bản nháp. Danh sách hỗ trợ nhóm tối đa 100 thành viên và mỗi tin văn bản tối đa 32 lượt nhắc tên. Escape đóng gợi ý. Đổi hội thoại, tài khoản hoặc quyền xem sẽ làm mới phạm vi.

Với nhóm được xác minh có quyền nhắc cả nhóm, danh sách có mục **Nhắc tất cả · @All**. Chọn mục bằng chuột hoặc dùng phím mũi tên rồi Enter để gắn một lượt nhắc cả nhóm vào bản nháp. Gõ `@All` rồi Enter mà không chọn mục chỉ gửi văn bản thường.

Lịch sử nhấn đậm đúng phần nhắc tên đã xác minh. Tin đến dùng màu nhấn của theme, tin gửi dùng màu chữ hiện có của bong bóng xanh. Toàn bộ văn bản vẫn xuống dòng, chọn và sao chép như tin thường.

Bản vá [egui-winit](vendor/egui-winit/LINUX_IME_PATCH.md) nhận preedit/commit Linux, không để context Enabled khóa Backspace/phím mũi tên; đổi editor tạo lại context. Không gửi trong composition, frame commit hoặc do phím giữ lặp sau commit.

Yêu cầu: kiểm thử bằng x-unikey thật, không chỉ chèn Unicode. Kiểm tra Tab, focus sau đổi cửa sổ/hội thoại, Backspace, chuột và nội dung tiếng Việt. Duy trì chữ dễ đọc, trạng thái disabled phân biệt được; đo tương phản nếu đổi token. Chưa có chứng nhận WCAG hoặc kiểm thử screen reader đầy đủ.

## Dữ liệu bất đồng bộ và ngân sách

UI chỉ gửi command, nhận event đã kiểm tra scope và vẽ. HTTP/WSS, SQLite, đọc phiên và giải mã ảnh thuộc worker. Tin/preview chỉ công bố sau lưu thành công; ACK chưa lưu được phải giữ cảnh báo không tự gửi lại.

| Giới hạn hiện tại | Giá trị |
| --- | --- |
| Hàng đợi command / event messaging | 16 / 4 |
| Drain UI live mỗi frame | Tối đa 8 event, ngân sách 3 ms |
| Tin trong pane / sidebar | 50 / tối đa 200 hội thoại |
| Tra tên người gửi | 64 ID/lượt; tên tối đa 512 byte |
| Danh bạ | 100 dòng/trang; SQLite tối đa 30.000 dòng |
| Texture sticker | 64 mục; payload RGBA 8 MiB |
| Cache sticker phía worker | 64 mục; payload RGBA 8 MiB |
| Cache ảnh media phía worker / GPU | Mỗi bên 32 mục; payload RGBA 16 MiB |
| Hàng đợi request / result ảnh media | 16 / 2; một decoder toàn process |
| Tra metadata avatar / cache metadata UI | Tối đa 64 ID/lượt / 256 mục |
| Cache GPU avatar | Tối đa 64 ảnh; payload RGBA 4 MiB |

Nút nhãn dán trên thanh soạn mở bộ 30 nhãn dán mặc định. Tab “Tìm nhãn dán” tìm theo từ khóa và tab “Bộ nhãn dán” tải các bộ công khai từ danh sách trả trực tiếp bởi dịch vụ nhãn dán đã xác thực. Chọn một bộ để xem hình trong lưới. Nút “Các bộ” hoặc Escape quay lại danh sách, nơi có thể cập nhật khi tải lỗi. Bấm một hình đã tải để gửi riêng, giữ phần chữ, trích dẫn và tệp đang soạn. Hội thoại thường đã xác minh quyền riêng tư và đang kết nối mới cho gửi. Bảng chọn tải thumbnail tĩnh theo vùng nhìn thấy và tự đóng khi đổi hội thoại, tài khoản, quyền riêng tư hoặc trang tin. Nhãn dán trong lịch sử hiển thị tối đa 130 đơn vị, hỗ trợ ảnh động khi có định dạng phù hợp và có thông báo khi thiếu ảnh. Worker tải ảnh theo nhu cầu, thử lại sau 30 giây khi lỗi và giữ cookie trong phiên Zalo.

Bấm chuột phải vào tin nhắn văn bản đủ dữ liệu gốc để mở menu cảm xúc. Khi tin đang có focus, Enter hoặc Shift+F10 mở cùng menu; Tab chọn biểu tượng và Enter thực hiện. Có sáu lựa chọn Tim, Thích, Cười, Bất ngờ, Buồn và Giận. “Gỡ cảm xúc của tôi” xuất hiện khi bản lưu có cảm xúc của tài khoản hiện tại. Huy hiệu bên dưới tin dùng số đã lưu từ sự kiện xác thực và đánh dấu khi có bạn tham gia.

Mục “Chọn nhiều tin nhắn” đánh dấu tin đang mở menu và cuộn tới tin đó nếu cần. Dùng ô chọn ở từng tin văn bản trên trang, rồi bấm “Sao chép” để đưa nội dung đã chọn vào clipboard theo thứ tự thời gian. Mỗi tin cách nhau một dòng trống. “Bỏ chọn” hoặc Escape thoát chế độ chọn. Escape vẫn dành cho bộ gõ khi đang soạn dấu. Đổi tài khoản, hội thoại, trang hoặc rời khung chat sẽ bỏ vùng chọn. Phạm vi gồm văn bản hiện trong lịch sử thường và giữ nguyên bản nháp.

Yêu cầu: không thêm SQL/network vào render, cache không giới hạn hoặc repaint liên tục để chờ I/O. Ngân sách payload không đo tổng RAM/VRAM; đo trước khi so với Electron.

## Bằng chứng và nghiệm thu

Mốc tên người gửi đã qua kiểm tra kỹ thuật và ảnh GUI tổng hợp; kết quả cập nhật trong [VALIDATION.md](VALIDATION.md). Điều này không thay thế nghiệm thu tài khoản thật. X11/IBus có kiểm thử Telex ON/OFF và chuyển focus; native Wayland chưa được xác nhận tương đương.

GUI không mạng dùng `--demo` hoặc fixture TLS cục bộ; `--live` tự đăng nhập.

Khi sửa UI:

1. Đọc tài liệu nguồn và quy tắc agent; ghi rõ hành vi thay đổi, phần chưa hỗ trợ.
2. Thêm kiểm thử cho logic có rủi ro: scope, stale event, ACK, bản nháp, IME; không chỉ kiểm tra ảnh không trắng.
3. Chạy kiểm tra phù hợp theo `VALIDATION.md`, giữ formatting và Clippy sạch.
4. Chụp riêng cửa sổ 1200×780 và 640×480 bằng hồ sơ tổng hợp; kiểm tra QR/retry, DM/nhóm, tên dài/không rõ tên, typing và resize.
5. Ghi điều kiện, kết quả, giới hạn; không dùng dữ liệu tài khoản thật trong ảnh/log/commit.

Ảnh tổng hợp tại `/tmp/zalo-rust-gui-check/`; tái tạo theo `VALIDATION.md`.

Các khoảng trống nghiệp vụ nằm tại `FEATURE_PARITY.md`; không suy diễn mức hoàn tất từ icon/theme.

Tạo bình chọn có mục **Cho thành viên thêm phương án** sau danh sách lựa chọn. Mục này tự bỏ chọn và bị khóa khi bật ẩn kết quả. Ở cửa sổ compact, người dùng cuộn phần nội dung để tới mục này, trong khi footer vẫn hiển thị.

Thẻ bình chọn đủ điều kiện có mục **Thêm phương án**, ô nhập và hai nút **Lưu phương án/Hủy**. Việc thêm giữ nguyên phiếu đã chọn. Chỉ nút lưu gửi yêu cầu. Nội dung nhập được giữ khi lỗi, và kết quả chưa rõ cho phép cập nhật nhưng khóa gửi thêm.

Tạo bình chọn có mục **Ghim bình chọn**, mặc định tắt. Khi đã tạo, giao diện phân biệt ghim đã xác nhận và chưa xác nhận được ghim. Cả hai đều kết thúc lượt tạo và chỉ hiện **Xong**, giữ nguyên bản nháp hội thoại. Thiếu quyền ghim hoặc bảng ghim đầy chặn yêu cầu trước khi tạo.

Từ **+ → Mở hội thoại → Tạo nhóm**, hộp thoại cho nhập tên, tìm bạn bè đã đồng bộ và chọn 2–10 người. Khi chuẩn hóa làm đổi tên, hiện **Tên nhóm sẽ dùng** trước nút tạo. Chỉ nút **Tạo nhóm** gửi yêu cầu; Enter không gửi. Giữ bản nháp và trạng thái chưa rõ kết quả qua lần đóng/mở hộp thoại. Phản hồi phải khớp tài khoản, thế hệ đăng nhập, quyền riêng tư và request ID. Sau xác nhận, hướng dẫn **Danh bạ → Nhóm → Cập nhật** để tìm nhóm; không tự dựng hội thoại hoặc thành viên.

Hàng chọn bạn bè cao 44 px, nội dung căn trái, tên dài rút gọn và hiện đầy đủ khi hover. Cả hàng nhận click; ID tương tác gắn với liên hệ và editor để kết quả tìm kiếm thay đổi không nhận nhầm thao tác đang nhấn. Kiểm tra cả tên ngắn trong modal thật, không chỉ tên dài lấp đầy hàng.
