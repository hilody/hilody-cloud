import 'package:flutter/widgets.dart';

/// The words of the server sign-in form, in Vietnamese and English.
class ServerStrings {
  const ServerStrings({required this.vietnamese});

  factory ServerStrings.of(BuildContext context) => ServerStrings(
    vietnamese: Localizations.localeOf(context).languageCode == 'vi',
  );

  final bool vietnamese;

  String _(String vi, String en) => vietnamese ? vi : en;

  String get subsonic => _('Subsonic / Navidrome', 'Subsonic / Navidrome');
  String get subsonicDesc =>
      _('Navidrome, Gonic, Airsonic…', 'Navidrome, Gonic, Airsonic…');
  String get webDav => _('WebDAV', 'WebDAV');
  String get webDavDesc =>
      _('Nextcloud, Synology, rclone…', 'Nextcloud, Synology, rclone…');
  String get emptySubsonic => _(
    'Kết nối server Navidrome, Gonic, Airsonic… của bạn để duyệt, tìm và nghe nhạc trên đó.',
    'Connect your Navidrome, Gonic, or Airsonic server to browse, search, and play your music.',
  );
  String get emptyWebDav => _(
    'Kết nối Nextcloud, Synology, rclone… của bạn để duyệt thư mục và nghe nhạc trên đó.',
    'Connect your Nextcloud, Synology, or rclone server to browse folders and play your music.',
  );
  String get setupHint => _(
    'Subsonic / Navidrome hoặc WebDAV (Nextcloud, Synology…).',
    'Subsonic / Navidrome or WebDAV (Nextcloud, Synology…).',
  );

  String get subIntro => _(
    'Địa chỉ và tài khoản bạn dùng để mở Navidrome (hoặc server Subsonic khác) trên trình duyệt. Hilody chỉ đọc, không sửa gì trên server.',
    'Use the address and account you use to open Navidrome or another Subsonic server in your browser. Hilody only reads data on the server.',
  );
  String get davIntro => _(
    'Địa chỉ WebDAV và tài khoản của server. Hilody chỉ đọc, không sửa gì trên server.',
    'Use your WebDAV address and server account. Hilody only reads data on the server.',
  );
  String get address => _('Địa chỉ server', 'Server address');
  String get subHelp => _(
    'http://192.168.1.10:4533 hoặc https://…',
    'http://192.168.1.10:4533 or https://…',
  );
  String get davHelp => _(
    'Nextcloud: https://…/remote.php/dav/files/<tên>',
    'Nextcloud: https://…/remote.php/dav/files/<name>',
  );
  String get http => _(
    'Kết nối không mã hoá: ngoài mạng nhà nên dùng https.',
    'Unencrypted connection. Use HTTPS outside your home network.',
  );
  String get user => _('Tên đăng nhập', 'Username');
  String get password => _('Mật khẩu', 'Password');
  String get show => _('Hiện mật khẩu', 'Show password');
  String get hide => _('Ẩn mật khẩu', 'Hide password');
  String get keep => _(
    'Để trống để giữ mật khẩu đã lưu.',
    'Leave blank to keep your saved password.',
  );
  String get originPassword => _(
    'Nhập lại mật khẩu khi đổi địa chỉ server',
    'Re-enter your password when changing the server address',
  );
  String get appPassword => _(
    'Nên dùng mật khẩu ứng dụng (thu hồi được). Nextcloud: Cài đặt › Bảo mật › Tạo mật khẩu ứng dụng.',
    'Use a revocable app password. In Nextcloud, go to Settings › Security › Create new app password.',
  );
  String get name => _('Tên hiển thị', 'Display name');
  String get auto => _(
    'Tự điền theo địa chỉ. Đổi được sau.',
    'Filled in from the address. You can change it later.',
  );
  String get checkAdd => _('Kiểm tra và thêm', 'Check and add');
  String get checkSave => _('Kiểm tra và lưu', 'Check and save');
  String get checking => _('Đang kiểm tra…', 'Checking…');
  String get cancel => _('Huỷ', 'Cancel');

  String get invalid => _(
    'Địa chỉ chưa đúng. Ví dụ: http://192.168.1.10:4533',
    'Invalid address. Example: http://192.168.1.10:4533',
  );
  String get rejected => _(
    'Server từ chối mật khẩu đã lưu. Nhập mật khẩu mới.',
    'The server rejected the saved password. Enter a new password.',
  );
  String get badPassword =>
      _('Sai tên đăng nhập hoặc mật khẩu', 'Incorrect username or password');
  String failed(String host) =>
      _('Không kết nối được $host', 'Can’t connect to $host');
  String get checkNetwork => _(
    'Kiểm tra server đang chạy và máy này cùng mạng với nó (cùng Wi-Fi, hoặc Tailscale đang bật).',
    'Check that the server is running and on the same network as this device (same Wi-Fi or Tailscale enabled).',
  );
  String get notSub =>
      _('Đây không phải server Subsonic', 'This isn’t a Subsonic server');
  String get notDav =>
      _('Đây không phải thư mục WebDAV', 'This isn’t a WebDAV folder');
  String get subDetail => _(
    'Địa chỉ có trả lời nhưng không theo chuẩn Subsonic. Navidrome thường ở cổng 4533; app Music của Nextcloud ở …/index.php/apps/music/subsonic.',
    'The server didn’t respond using Subsonic. Navidrome usually uses port 4533. Nextcloud Music uses …/index.php/apps/music/subsonic.',
  );
  String get davDetail => _(
    'Nextcloud: dùng địa chỉ …/remote.php/dav/files/<tên đăng nhập>. Synology: bật WebDAV Server trong DSM.',
    'For Nextcloud use …/remote.php/dav/files/<username>. For Synology enable WebDAV Server in DSM.',
  );
  String get digest => _(
    'Server chỉ nhận đăng nhập Digest',
    'Server requires Digest authentication',
  );
  String get digestDetail => _(
    'Hilody chưa hỗ trợ Digest. Bật đăng nhập Basic trên server (qua HTTPS) rồi thử lại.',
    'Hilody doesn’t support Digest yet. Enable Basic authentication over HTTPS on the server and try again.',
  );
  String get busy =>
      _('Server bận, thử lại sau', 'Server busy, try again later');
  String get actionFailed =>
      _('Không thực hiện được thao tác', "Couldn't complete the action");
  String get different => _(
    'Đường này là thư mục khác, không chứa nhạc của tài khoản này.',
    'This path points to a different folder without this account’s music.',
  );
  String get asNew => _('Thêm thành tài khoản mới', 'Add as a new account');

  String added(String name) => _('Đã thêm “$name”', 'Added “$name”');
  String addedDav(String name) => _(
    'Đã thêm “$name” · chọn thư mục đưa vào Thư viện',
    'Added “$name” · choose a folder for your library',
  );
  String saved(String name) => _('Đã lưu “$name”', 'Saved “$name”');
  String duplicate(String name) =>
      _('Tài khoản này đã có: $name', 'Account already added: $name');

  String drop(int n) =>
      _('Bỏ $n thư mục khỏi Thư viện?', 'Remove $n folders from the library?');
  String dropDetail(String folders, String path) => _(
    'Địa chỉ mới ($path) không chứa “$folders”. Bài trong thư mục này rời thư viện. Lịch sử giữ tên bài. Bài đã ♥ hoặc trong playlist vẫn ở lại Thư viện.',
    'The new address ($path) doesn’t include “$folders”. Songs leave the library. History keeps song titles. Liked songs and songs in playlists stay in the library.',
  );
  String rebase(String name) => _(
    'Thư mục nằm trong địa chỉ mới được giữ, đường dẫn tính lại theo gốc mới. Tệp trên $name không bị xoá.',
    'Folders under the new address keep their paths relative to the new root. Files on $name are untouched.',
  );
  String get dropSave => _('Bỏ và lưu', 'Remove and save');
}
