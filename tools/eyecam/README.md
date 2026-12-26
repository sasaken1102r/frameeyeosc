# eyecam — Steam Frame の目のカメラを録画する

Valve のアイトラッカーを動かしたまま、IR の目のカメラ映像（左右 400×400、8bit、ふつう 90 fps）と、
同じ時刻の Valve の推定値（開き具合・視線など、`/dev/shm/eye-server.mmap`）をいっしょに記録する。
まぶた・見開きモデルの学習データ用。常駐モードでは、目の映像からその場で目の開き・見開き・細め・瞳孔を計算して、
frameeyeosc 向けの共有メモリに書く（「ライブ処理」の節）。

- `eyecam-rec` … 録画する本体。ユーザー（steamos）で動かす。root 不要
- `eyecam-grab` … sudo で動かす小さな補助。共有バッファの「ファイル記述子」を rec に渡したら即終了する

使い方は 2 通り:

- **1 回録って終わる**（ターミナルで操作）: `~/.local/lib/eyecam/eyecam-rec --cues protocol_widen.txt` → `sudo ~/.local/lib/eyecam/eyecam-grab`
- **常駐して VR パネルから録る**: `~/.local/lib/eyecam/eyecam-rec --serve` を起動して、SteamVR を起動するたびに 1 回 `sudo ~/.local/lib/eyecam/eyecam-grab`。
  あとはパネルが `ctl.sock` に `start` を送るたびに録画する（仕様は下の「パネル向け仕様」）。その間ずっと、ライブ処理の結果が
  `/run/user/1000/eyecam/live` に出る

## 手順（1 回録って終わる）

### 0. ビルド（済んでいれば不要）

```sh
cd ~/eyecam-src
~/.cargo/bin/cargo build --release
```

録画中の eyecam-rec があるときはビルドしないこと（`pgrep -a eyecam-rec` で確認）。

### 1. 前準備

- SteamVR が動いていて、アイトラッキングが有効になっていること
- **frameeyeosc が動いていること**（Valve の推定値はクライアントが要求している間しか出ない。rec は読むだけで要求しない）

### 2. 録画を待ち受ける（ターミナル 1）

```sh
~/eyecam-src/target/release/eyecam-rec --cues ~/eyecam-src/protocol_widen.txt
```

待ち受けを始めると、次に打つコマンドを表示する。

### 3. バッファを渡す（ターミナル 2、ここだけ sudo）

```sh
sudo /home/steamos/eyecam-src/target/release/eyecam-grab
```

`passed 2 buffer(s) to eyecam-rec ... done` と出て終われば OK。

### 4. ヘッドセットをかぶる

目の映像が流れているのを見つけて確認（約 2 秒）→ 録画開始。映像は、近接センサーが「かぶっていない」と言っていても探す
（顔やフェイスクッションによっては、かぶっていても `--prox-min` を超えないため）。センサーが装着中（`--prox-min` を **1 秒続けて**
超える）のあいだは 1 秒ごと、そうでないときは 2 秒ごとにバッファを見る。カメラが止まっていればバッファは何も変わらないので、
1 回見るのは約 2.5 ms で済む。
`--cues` を付けていれば、開始と同時にビープで合図が始まる（下の表）。
5 秒ごとに左右の fps、Valve サンプルの Hz、書き込み量、空き容量を表示する。
途中で外すと「止まった」と判断して再探索し、かぶり直せば同じセッションに続けて記録する（録画時間は止まらない）。
Ctrl-C で途中終了しても、そこまでのファイルはちゃんと閉じる。

注意: 目のカメラは、ちゃんとかぶっていなくても（レンズの中が映るだけでも）流れることがある。
近接センサーではロックを止めないので、手に持っているうちに映像が流れれば、そこで録画が始まることがある。

### 5. PC に持ってきて見る

```sh
scp -r steamos@<FrameのIP>:eyecam/rec_2026-10-03_15-00-00 .
pip install numpy pillow
python convert.py rec_2026-10-03_15-00-00          # 30 フレームごとに PNG（png_L/, png_R/）
python convert.py rec_2026-10-03_15-00-00 --mp4    # eye_L.mp4 / eye_R.mp4（ffmpeg が必要）
python convert.py rec_2026-10-03_15-00-00 --dump   # lock_dump.png（枠合わせの確認用）
```

どっちが左目かはバッファに書いてないので、**メモリ上の並び**で決めている: 2 つのカメラのスロットは別々に確保されていて、
アドレスが小さい方のグループ（スロット 0–3）が**右目**（R）、+64 バイト遅れて始まる方（スロット 4–7）が**左目**（L）。
2026-10-07 に片目ずつ閉じて確かめた（Valve の目ごとの開き具合は閉じた目で 0 になり、eyecam はもう片方の目を閉じたと言っていた）。
それまでは小さい方を L と呼んでいて（0.7.2〜）、左右が逆だった（look_up での瞳の動きや虹彩の大きさでは左右を見分けられなかった）。
決めた理由は meta.txt の `camera_assignment` に残る。画の見た目でグループ分けした結果が並びと食い違ったら、そこに `WARNING` が付く
（自動では入れ替えない）。`--swap` は L と R の**名前だけ**を入れ替える（試す用）。上下反転はカメラについていくので、名前を入れ替えても
左目のカメラ（アドレスが後ろのほう）の画が反転され、もう片方はそのまま。左右がおかしく見えても `--swap` では直らない
（`camera_assignment` と、片目ずつ閉じたときの Valve の開き具合を見て、issue で知らせてね）。
raw は無加工で、左目のカメラの画は上下逆さまのまま保存している（convert.py は見る用にだけ上下反転する。180° 回転ではない）。
どのファイルが逆さまかは meta.txt の `upside_down_eye`（`L` / `R`。`--swap` で録ると `R`。片目しか流れていないときは `none`）。
2026-10-07 からの録画は meta.txt に `eye_files=anatomical` があり、eye_L.raw が左目。それより前の録画（これがない）は
eye_L.raw が右目、eye_R.raw が左目（上下逆さま）。`--replay` と convert.py はこれを見て読む。
片目しか流れていない（`--allow-one-eye` で録る・ライブ処理する）ときは、どちらの目かわからない。L と呼ぶが、画は反転しない
（2026-10-07 より前と同じ。meta.txt の `camera_assignment` にもそう書く）。

## 常駐モード（`--serve`）

```sh
# 起動（ターミナルを閉じても動き続けるように）
systemd-run --user --unit eyecam ~/eyecam-src/target/release/eyecam-rec --serve
# または
nohup ~/eyecam-src/target/release/eyecam-rec --serve > /tmp/eyecam-rec.log 2>&1 &
```

1. 起動直後は `waiting_fds`。SteamVR が動いている状態で `sudo /home/steamos/eyecam-src/target/release/eyecam-grab` を 1 回
2. バッファを受け取ると `idle`。以後はパネルから `start` / `stop`
3. アイトラッカーが終了・再起動したり、かぶっているのにバッファが 2 分間まったく更新されなかったりしたら、
   バッファを手放して `waiting_fds` に戻る（grab 用ソケットも作り直す）。道具が入っていれば自動で取り直す。入っていなければもう一度 `sudo ~/.local/lib/eyecam/eyecam-grab` してね。
   ここで「かぶっている」は、近接センサーが `--prox-min` を超えているか、Valve のアイトラッカーが新しいサンプル（`producer_state` 1）を
   出している（カメラが動いている）こと。近接センサーの線は既定で SteamVR 自身の線と同じなので、それを超えていればふつうは SteamVR もカメラを動かしていて、置いてある間に取り直しをくり返すことはない
4. 止めるときは `systemctl --user stop eyecam`（または `kill`）。録画中なら、そのセッションをきちんと閉じてから終わる。
   終了すると status.json に `state: "stopped"` を書き、`ctl.sock` は消える

録画のたびに、プロトコルは `~/eyecam-src/protocol_<名前>.txt` から読む（`start` の引数が名前、省略時は `widen`）。
ロックが生きていれば（スロットが更新され続けていれば）探し直さずにすぐ録画を始め、そうでなければかぶるのを待って探し直す。
映像が `--wait-lock`（既定 300 秒）以内に見つからなければ `error` になる。

## パネル向け仕様（status.json / ctl.sock）

場所は既定で `/run/user/1000/eyecam/`（ディレクトリは 0700、`--serve` / `--fake` とも `--run-dir DIR` で変更可）。
uid 1000（steamos）前提で `/run/user/1000` は固定（`XDG_RUNTIME_DIR` は見ない）。eyecam-grab からバッファを受け取るソケット
`/run/user/1000/eyecam.sock` はこのフォルダの外にあり、`--run-dir` を変えても動かない。

### タブを出す条件

**run dir がある**、**status.json の `state` が `stopped` でない**、**`updated_unix` が 5 秒以内**、の 3 つがそろったとき。

- status.json は **どの状態でも**（`waiting_fds` や `idle` でも）約 10 Hz で書き直す。録画や探索の処理とは別スレッドなので、
  処理中でも止まらない（1 秒以内の鮮度を前提にしてよい）
- きちんと終了したとき（SIGTERM / Ctrl-C）は `state: "stopped"` を書いて終わる（ディレクトリと status.json は残り、ctl.sock は消える）
- 落ちたとき（kill -9 など）は `updated_unix` が古くなるので、5 秒でタブが消える

### status.json

一時ファイルに書いてから rename で置き換える（読みかけが壊れることはない）。1 行の JSON。

```json
{"version":1,"state":"recording","message":"録画中","message_en":"Recording","has_buffers":true,"locked":true,"fps_l":90.000,"fps_r":90.000,
 "step_index":2,"step_count":17,"step_label":"normal","step_remaining_s":3.412,"elapsed_s":6.588,"total_s":84.500,
 "session_dir":"/home/steamos/eyecam/rec_2026-10-04_10-00-00","protocol":"widen","prox":31.000,"search":"",
 "last_session_aborted":false,"calib_state":6,"recalib_suggested":false,"baseline":"ready","warmup_remaining_s":0.000,
 "calib_saved":true,"widen_sensitivity":0.500,"dev":false,"setup_done":true,"last_calib_widen":"measured",
 "calib_failed_eye":"","user_look_down_default":[false,false],"user_look_down_previous":[false,false],"user_squint_default":[false,false],"user_squint_previous":[false,false],"live":true,"live_ms":1.05,"pupil_l":0.967,"pupil_r":0.978,"cam_fps":[90.012,89.987],"prox_min":20.000,
 "search_detail":{"candidates":8,"refresh_hz":90.000,"slots":8,"both_eyes":true,"stopped_at":"","changed_blocks":128,"unix":1791099990.000},
 "last_calib":{"time":"2026-10-04 09:51:03","ok":true,"failed_eye":"","message":"校正できた（かぶり）","message_en":"Calibrated",
  "pupil_frames":[470.000,482.000],"normal_frames":[486.000,486.000],"pupil_x":[238.000,252.000],"pupil_y":[201.000,194.000],
  "window":[[186.000,346.000],[180.000,340.000]],"fps":[90.000,90.000]},
 "last_error":"","last_error_en":"","last_error_unix":0.000,
 "lid_veto":{"on":true,"runs_per_s":4.200,"fired":12,"ms_mean":0.520,"ms_max":1.310},"lower_lid":false,
 "driftlog":{"on":false,"path":"","rows":0,"bytes":0,"full":false,"error":""},"wide_line":false,
 "started_unix":1791090000.000,"headset_off_count":2,
 "stored":{"scanned_unix":1791099995.000,"rec":{"count":13,"bytes":25310000000},"calib_images":{"count":52,"bytes":21940000000},
  "deleting":"","deleted":null},
 "pid":1234,"updated_unix":1791100000.123}
```

| フィールド | 型 | 中身 |
|---|---|---|
| `version` | int | この形式の版。今は 1 |
| `state` | string | `waiting_fds`（grab 待ち）/ `idle`（待機中。バッファを受け取ったらすぐこれになる。HMD をかぶっていない間は `message` が `HMD をかぶってね（目の映像を待ってるよ）`）/ `searching`（`start` を受けて、かぶるのと映像を待っている）/ `recording` / `calibrating`（`calib wear` / `calib user` を受けてから終わるまで。映像待ちの間も `calibrating`）/ `error`（直前の録画か校正が失敗。次の `start` / `calib` まで残る）/ `stopped`（eyecam-rec が終了した） |
| `auto_grab` | string | 自動 grab の状態（「sudo なしで使う」の表）。`--serve` 以外は `""`。バッファを dsp_service からもらうとき（`source` が `dsp`、または `auto` で使える eyecam-grab がないとき）は `dsp`（eyecam-grab は要らないので、パネルは道具を入れてとは言わない）。`auto` で dsp_service が続けて 5 回（15 秒ほど）つながらなかったら `dsp_unreachable`（パネルは道具を入れる手順を出す。そのあいだも dsp_service につなぎ直し、道具が入って使えるようになったらそちらに切り替える） |
| `source` | string | 今バッファをどこからもらっているか: `grab`（eyecam-grab）/ `dsp`（Valve の dsp_service。下の「settings.json」の `source`） |
| `source_setting` | string | `source` の設定（`--source` か settings.json）: `grab` / `dsp` / `auto`（既定） |
| `grab_outdated` | bool | eyecam-rec の隣の eyecam-grab が、入っている eyecam-grab（`/home/.eyecam/eyecam-grab`）より新しい版（更新で新しい eyecam-grab が届いた）。true なら `install_grab.sh` をもう一度 sudo で実行してもらう。どちらかが無いときは false。版はバイナリに埋め込んだ印 `EYECAM_GRAB_VERSION=<n>;` で比べる（同じソースでもビルドごとにバイトは変わるため。印の無い古いビルドは 1）。`src/bin/eyecam-grab.rs` を変えたら、その番号を上げる（上げ忘れはテストが止める） |
| `grab_state` | string | 入っている eyecam-grab（`/home/.eyecam/eyecam-grab`）の今の状態。**どの state でも、どの `source` でも**入る（1 秒おきに見直す）: `ready`（使える）/ `missing`（入っていない）/ `no_cap` / `too_old` / `unsafe: …`（意味は下の「sudo なしで使う」の表と同じ）。`auto_grab` は自動の grab を試しているあいだの様子なので、dsp_service を使っているとき（`auto_grab` が `dsp`）でも道具が入っているかはこちらで見る。パネルの「映像のもらい方」カードが使う。このフィールドがない古い eyecam-rec もある（パネルは「わからない」として道具の行を出さない） |

> 安全のための下限: `src/autograb.rs` の `MIN_SAFE_GRAB_VERSION` より古い eyecam-grab は、入っていても自動では起動しない（`auto_grab` が `too_old`、`grab_outdated` も true）。eyecam-grab に安全上の問題が見つかったときだけこの下限を上げる。ふつうの変更は `EYECAM_GRAB_VERSION` を上げるだけ（入れ直しのお知らせが出るが、古い道具のまま動き続ける）。

| `has_buffers` | bool | バッファを持っている（`sudo ~/.local/lib/eyecam/eyecam-grab` が成功した）。映像が流れているかどうかとは別。`waiting_fds` のときだけ false |
| `message_en` | string | `message` と同じ内容の英語（パネルを英語で表示するとき用）。例: `Put the headset on (waiting for the eye cameras)`、`Recording`、`Saved: rec_…`、`Calibrated`、`Calibrated (couldn't measure widening, using the usual width)`。訳は `src/message_en.rs` にまとめてあり、訳のない文が来たら日本語のまま入る |
| `message` | string | そのまま表示できる日本語の短文。例: `パネルの「目のカメラ」タブで、目のカメラの道具を入れてね`、`HMD をかぶってね（目の映像を待ってるよ）`、`録画中`、`保存した: rec_…`、`保存した（途中で止めた）: rec_…`、`中止した`。`idle` でかぶっていてライブ処理がオンのときは、`見開きの幅がまだわからないので仮の値。一度だけ calib wear をしてね`（`calib_saved` が false）/ `見開きの基準を覚えているところ（目を開けて、ふつうに前を見ていてね）`（`warming`）/ `目の値を出しているよ` |
| `locked` | bool | 目の映像の位置をつかんでいて、今も流れている。**`recording` / `calibrating` 中に false** なら、映像が止まって（HMD を外したなど）探し直している。そのとき `message` は `search` に合わせた文（ふつうは `HMD をかぶってね（目の映像を待ってるよ）`）。時間・合図・`step_*` はそのまま進む。`idle` でもライブ処理がオンなら、かぶっている間は true |
| `fps_l`, `fps_r` | number | 録画中の左右のフレームレート（直近 1 秒）。録画中以外と、探し直し中は 0 |
| `step_index` | int | いまのプロトコルの段の番号。**0 から**数えて、段が変わるたびに必ず変わる（パネルは「段 `step_index+1` / `step_count`」と出せる）。全段が終わると `step_count`（このとき `step_label` は `end`）。録画中以外は -1 |
| `step_count` | int | プロトコルの段の数（`searching` / `recording` / `calibrating` のとき）。それ以外は 0 |
| `step_label` | string | `lead_in` / `normal` / `widen` / `close` / `squint` / `look_up` / `look_down` / `look_left` / `look_right` / `bright` / `dark` / `end`（自作プロトコルならそのラベル）。録画中以外は `""` |
| `step_remaining_s` | number | いまの段の残り秒数。`lead_in`（最初の 3 秒）の間はこれでカウントダウンを出せる |
| `elapsed_s`, `total_s` | number | 録画開始からの秒数 / 録画の長さ（プロトコルの長さ + 1.5 秒）。`total_s` は `searching` のときから入る |
| `session_dir` | string | 録画中（と、そのあとの `idle`）のセッションディレクトリ。無ければ `""` |
| `protocol` | string | 録画中（と、そのあと）のプロトコル名 |
| `prox` | number | 近接センサーの値（読めなければ -1）。`prox_min` を超えるとかぶっている |
| `search` | string | 映像を探していて `locked` が false のとき、見つからない理由: `not_worn`（近接センサーが「かぶっていない」と言っていて、Valve の視線トラッカーも新しいサンプルを出しておらず、映像も見つからない。`message` は `HMD をかぶってね（目の映像を待ってるよ）`）/ `no_video`（かぶっている〔近接センサーがそう言っている・センサーが読めない・センサーは「かぶっていない」でも Valve の視線トラッカーが新しいサンプルを出している（センサーが低く読む顔がある）のどれか〕のに、バッファに目の映像が流れていない。`message` は `目の映像がまだ流れていない（SteamVR の視線トラッキングはオン？）`）/ `one_eye`（片方のカメラの映像しか見つからない。`message` は `片目しか映っていない（ちゃんとかぶれてる？）`）。ロックしているとき・探していないとき（ライブ処理がオフなど）・探し始めて最初に見るまでは `""`。このフィールドがない古い eyecam-rec もある |
| `last_session_aborted` | bool | 直前の録画が最後まで行かなかった（stop など）。その meta.txt は `aborted=1` |
| `calib_state` | int | ビットの和: 1 このかぶりで `calib wear` した / 2 ユーザー校正済み（`calib user`）/ **4 自動の基準線ができた（校正しなくても `eye_wide` などが使える）**。かぶり直す（映像が 10 秒以上止まるなど）と 1 と 4 は落ちる。**4 は `setup_done` が true になるまで立たない**（最初の準備が済むまで frameeyeosc はカメラを使わない。基準線を覚える計算は裏で続けている） |
| `waiting_for_eyes` | bool | HMD を外してまたかぶったように見えたが、そのあと映像にまだ両目が見えていない（`livesvc::EYES_SEEN_S`）: `headset_off_count` にまだ数えていない（目のカメラの覚え直しのほうは待たずに始めている）。置いてある HMD でカメラが動いているあいだもこれ。ライブ処理がオフのあいだは false（何も映像を見ていない）。パネルの診断の「かぶり直し」の行に出る。パネルの「細めの学習用に撮る」は、録画の始まりか終わりでこれが true なら、そのときの `headset_off_count` を「わからない」として扱う。このフィールドがない古い eyecam-rec もある |
| `recalib_suggested` | bool | 今は常に false（基準線がかぶっている間ずっと追従するので、やり直しをすすめる必要がなくなった。互換のため残している） |
| `baseline` | string | 自動の基準線（ふだんの目の開き）: `warming`（覚えているところ。`eye_wide` は 0）/ `ready`。かぶり直すと `warming` に戻る |
| `warmup_remaining_s` | number | `warming` のとき、あと何秒ぶんの「使えるフレーム」（目を開けて、ふつうに前を見ている）が要るか。`ready` なら 0。かぶってから約 35 秒で使えるようになる |
| `calib_saved` | bool | calib.json に見開きの幅を測れた `calib wear` が 1 回以上ある（見開きの幅の履歴がある）。false の間は見開きの幅が仮の値 |
| `setup_done` | bool | 成功した `calib wear` が一度でもある（見開きが取れなかった部分成功も含む）= パネルの最初の準備が済んだ。calib.json の `setup_done` に保存され、ずっと残る（このフィールドがない古い calib.json は、見開きの履歴があれば true） |
| `last_calib_widen` | string | 直近の `calib wear` の見開き: `measured`（測れた）/ `default`（取れなかったので履歴の中央値の幅を使った）/ `""`（まだしていない、この起動で失敗した、または見開きを記録する前の calib.json）。calib.json の `wear.widen` に残るので、再起動しても変わらない。片目だけ失敗したとき（下の `calib_failed_eye`）は、通った目の見開きで決める |
| `calib_failed_eye` | string | 直近の `calib wear` で失敗した目: `L` / `R`（**片目だけ失敗。校正は通っていて**、その目は前の校正の値〔その目で測れた値のときだけ。なければ、または前の校正でも同じ目が失敗していたら、もう片目の値と履歴から作った仮の値〕を使っている。`message` は「校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[12/486、90 必要]」のように言う）/ `LR`（両目とも失敗。`state` は `error`）/ `""`（両目とも通った、またはまだしていない）。`L` / `R` は calib.json の `wear.failed_eye` に残るので、再起動しても変わらない。パネルは `L` / `R` のとき、その目について「かぶり直してもう一度」を案内できる。frameeyeosc はこのときも両目ともカメラの値で動かす（失敗した目だけ Valve のまぶたに戻す仕組みはまだない。瞳も閉じた目も見えないフレームは使われないので、外れるのは前の値・仮の値の分だけ） |
| `user_look_down_default` | [bool, bool] | この起動の直近の `calib user` で、下を見たときの補正を標準の値にして通した目 `[左, 右]`（細めは測れた。`message` は「校正できた（右目は下を見たときの補正を標準の値にしたよ）」。下の「校正」）。この起動でまだしていない、失敗した、両目とも測れたときは `[false, false]`。再起動すると `[false, false]` に戻る（calib.json では、その目の `pitch_c` が `[0, 0, 0]`・`pitch_lo` / `pitch_hi` が -90 / 90 になっている）。パネルは校正の直後のカードにこれを使う |
| `user_look_down_previous` | [bool, bool] | 同じ `calib user` で、下を見たときの補正を**前のユーザー校正の値のまま**にして通した目 `[左, 右]`（その目の下を見る段が取れず、前のユーザー校正にその目の測れた補正があったとき。`message` は「校正できた（右目は下を見たときの補正を前の値のままにしたよ）」）。ひとつの目が `user_look_down_default` とこれの両方で true になることはない。ほかは `user_look_down_default` と同じ（失敗・まだ・両目とも測れた・再起動で `[false, false]`）。パネルは校正の直後のカードにこれも使う |
| `user_squint_default` | [bool, bool] | 同じ `calib user` で、細めが閉じた目より狭く測れた（`f_sq` が -0.5 未満。強く細めすぎて閉じた目と区別できない）ので、細めを**標準の値**（`f_sq` 0.31、`sq_depth` なし）にして通した目 `[左, 右]`（前のユーザー校正がない、またはその目の細めが測れた値でない〔`sq_depth` なし〕とき。`message` は「校正できた（右目は細めが強すぎて閉じた目と区別できなかったので、細めは標準の値にしたよ）」）。下を見たときの補正はその目もこの校正の値（取れなければ上の `user_look_down_*` のとおり）。失敗・まだ・再起動で `[false, false]` |
| `user_squint_previous` | [bool, bool] | 同じく、細めを**前のユーザー校正の値**（その目の `f_sq` / `sq_depth`）にして通した目 `[左, 右]`（前のユーザー校正にその目の測れた細め〔`sq_depth` あり〕があったとき。`message` は「…細めは前の値を使うよ」）。ひとつの目が `user_squint_default` とこれの両方で true になることはない |
| `widen_sensitivity` | number | 見開きの感度 0〜1（`set widen_sensitivity`。既定 0.5）。どの state でも入っている |
| `dev` | bool | 開発者モード（settings.json の `"dev": true`、既定 false）。true のときだけ校正のたびの目の映像（`eye_L.raw` など）も残す（下の「settings.json」）。録画（`start`）はこれに関係なく誰でも使える。settings.json を手で書き換えると、再起動しなくても次の書き直しで反映される |
| `live` | bool | ライブ処理がオン（バッファを持っていて `live on`）|
| `live_ms` | number | ライブ処理の 1 フレーム（片目）あたりの時間、直近 1 秒の平均（ms）。2026-11 からグリントを追う時間（1 フレーム 30 µs ほど）も入る |
| `preview` | bool | 目のプレビューの映像（下の「目のプレビュー」）をいま出している（`preview on` から 3 秒以内で、ファイルがある）。このフィールドがない古い eyecam-rec は映像を出せない |
| `pupil_l`, `pupil_r` | number / null | 目ごとの、直近 2 秒のフレームのうち瞳が見つかった割合（0〜1）。校正が「瞳が見えたフレーム」を数えるのと同じ数え方（閉じたまぶたのしわを除いた後）。ライブ処理がオフのときと、その目の映像が止まったときは `null`。**`locked` は映像が流れているという意味だけ**なので、校正の前に瞳が見えているかはこちらで見る。ふだん（目を開けて前を見ている）は 0.95 前後、目を閉じると 0。`calib wear` は普段の段（約 5.4 秒）のうち約 1 秒ぶん（90 fps で 90 フレーム、約 18%）以上で瞳が要る。`--fake` では 0.97 / 0.95 |
| `cam_fps` | [number / null, number / null] | 目ごと `[左, 右]` の、カメラが届けている毎秒の枚数（直近 2 秒のフレームの、カメラの時刻で数える）。ロックしていてライブ処理がオンのときだけ。そうでないときと、その目の映像が 0.5 秒止まったときは `null`。Valve のアイトラッカーがカメラの速さを決める（ログ `~/.local/share/Steam/logs/eyetracking*.txt` の `CStereoAdspCams: Set framerate`）ので、ふつうは 90 だが 72・80・120 もあり、**ヘッドセットによっては 15**。eyecam はどの速さでも動く（下の「遅いカメラ」）。`--fake` では `--fake-camfps` の値（既定 90） |
| `prox_min` | number | `--prox-min`（近接センサーがこれを超えて 1 秒たつと「かぶっている」）。既定は SteamVR 自身の線: SteamVR のサーバーのログ（`~/.local/share/Steam/logs/vrserver.txt`、なければ `vrserver.previous.txt`）が起動のたびに出す `Proximity sensing enable: proxfar N` の 0.8 倍（N はヘッドセットごとの工場出荷時の値。9 なら 7.2）。ログに無いか、20 を超えるときは 20。起動したときにジャーナルに `proximity: worn above 7.2 (SteamVR's: …)` と出る。ログは起動したときに 1 回だけ読むので、SteamVR がまだ一度もこの行を出していないうちに起動した eyecam-rec は、起動し直すまで 20 のまま。パネルの診断が `prox` と並べて出す |
| `search_detail` | object / null | 直近に目の映像を探したときに見えたもの（パネルの診断用）。探すたびに書き換え、ロックしたあとも残る。まだ一度も見ていなければ `null`。`candidates`（変化したメモリの中で絵に見えたフレームの数）、`refresh_hz`（そのうち選んだバッファの候補が 1 秒に何回書き換わったかの中央値。選んだバッファの候補が 2 つ未満なら 0）、`slots`（見つかったリングのスロット数。ふつう 8）、`both_eyes`（両目のスロットがそろった）、`stopped_at`（どこで止まったか: `""` 見つかった〔両目〕/ `no_candidates` 絵に見える候補が 2 つ未満 / `split_buffers` 候補は 2 つ以上あるが、いちばん多いバッファでも 2 つ未満（ほかのバッファに散らばっている）/ `not_refreshing` 1 秒に 3 回以上書き換わる候補が 2 つ未満 / `few_slots` リングのスロットが 2 つ未満か、両方のカメラのスロットはあるが 4 つずつそろっていない / `one_eye` 片目のスロットだけ）、`changed_blocks`（その前に変化した 64 KiB のブロックの数。0 ならバッファに何も書かれていない）、`unix`（見た時刻） |
| `last_calib` | object / null | 直近の `calib wear`（この起動でしたもの、なければ `~/eyecam/calib_*/calib_result.json` のいちばん新しい wear のもの。どちらも無ければ `null`）。`time`（ローカル時刻 `YYYY-MM-DD HH:MM:SS`）、`ok`、`failed_eye`（`calib_failed_eye` と同じ。`failed_eye` の無い古い calib_result.json は、失敗なら `LR`）、`message` / `message_en`、目ごとの `[左, 右]` で `pupil_frames`（普段の段で瞳が見えたフレーム）・`normal_frames`（普段の段のフレーム）・`pupil_x` / `pupil_y`（普段の段の瞳の位置の中央値、px）・`window`（瞳を探した枠の左右 `[[左目の左, 左目の右], [右目の左, 右目の右]]`）・`fps`（その校正のときのカメラの毎秒の枚数）。無い値は `null`。途中で止めた校正もここに入る（`ok` false、`message` は `途中で止めた`） |
| `last_error`, `last_error_en`, `last_error_unix` | string / string / number | 直近に `state` が `error` になったときの `message`（とその英語）と時刻（UNIX 秒）。`state` が戻っても残る。まだ無ければ `""` と 0 |
| `lid_veto` | object | まぶたの拒否権（下の「まぶたの拒否権」）。`on`（settings.json の `lid_veto`。既定 false）、`runs_per_s`（CNN を回した回数、両目で直近 1 秒の毎秒）、`fired`（拒否権を出した回数）、`ms_mean` / `ms_max`（CNN 1 回の時間の平均と最大、ms）。`fired` と時間はライブ処理が始まってから数える。このフィールドがない古い eyecam-rec もある |
| `lower_lid` | bool | 下まぶたの持ち上がりの試作（settings.json の `lower_lid`。既定 false）がライブで動いているか。true のときだけ共有メモリの `lower_lid` に値が入る。このフィールドがない古い eyecam-rec もある |
| `driftlog` | object | ドリフトの記録（下の「ドリフトの記録」）。`on`（記録中。`driftlog on` から `off` まで）、`path`（書いているファイル。`off` のあとは最後のファイル。まだ一度も無ければ `""`）、`rows`（書いた行数）、`bytes`（ファイルの大きさ）、`full`（50 MB に達したのでそれ以上書いていない。`on` のまま）、`error`（書けなくなった理由。ふつうは `""`）。このフィールドがない古い eyecam-rec もある |
| `wide_line` | bool | 見開きの縁の試験（settings.json の `wide_line`。既定 false）がライブで動いているか（下の「見開きの縁」）。このフィールドがない古い eyecam-rec もある |
| `started_unix` | number | この eyecam-rec が起動した時刻（UNIX 秒）。`headset_off_count` は起動ごとに 0 から数えるので、比べるのは同じ `started_unix` どうしだけ |
| `headset_off_count` | int | 起動してから、HMD を外して（10 秒以上。`livesvc::NEW_WEAR_OFF_S`）またかぶった回数。外したとみなすのは、待機中にライブ処理がオンで目の映像が止まった（`locked` が false。映像が戻ったときに数える）か、近接センサーが一度「かぶっている」を読んだあとに「かぶっていない」を読み続けた（また「かぶっている」を読んだときに数える。そのあいだずっと目の映像が流れ続けていたら数えない。下の「かぶり直し」と同じ）とき。SteamVR のアイトラッカーが動いたまま置いてあった HMD（センサーが線より上を読んでいて、カメラも動いている）をかぶったときは、映像が 10 秒以上止まらなければ数えない。どちらもサスペンドの時間も数える時計（CLOCK_BOOTTIME）で測るので、外して Frame がスリープしても数える。1 回の取り外しは、先に戻った方で 1 回だけ数える。ただしライブ処理がオンなら、そのあと映像に両目が見えてから数える（どちらの目も直近 1 秒の映像の半分以上で瞳が見つかるか、直近 10 秒の映像の 4 分の 1 以上で見つかる。`livesvc::EYES_SEEN_S`）。目の写っていない映像が流れているあいだ（置いてある HMD でカメラが動いている）は外したままで、本当にかぶったときに 1 回数える。目のエンジンが合図を新しいかぶりとして受けたとき（直前 10 秒に瞳がない。手に持っていてセンサーは「かぶっている」のまま、映像だけ止まって戻ったときなど）も、そのあと両目が見えたら数える。同じ取り外しはどちらで見ても 1 回（`livesvc::OffCount::worker_wear`。最後に数えてから 10 秒以内のものも同じ取り外し）。録画・校正のあいだに目のエンジンが受けた分は数えずに捨てる。録画・校正のあいだは数えない（`livesvc::OffCount`）。パネルの「細めの学習用に撮る」が、2 本の録画のあいだに外したかを見るのに使う。このフィールドがない古い eyecam-rec もある |
| `stored` | object | データのフォルダ（`--out`、ふつうは `~/eyecam`）に残っていて、パネルの「データ」から消せるもの（下の「保存してるデータ」）。`scanned_unix`（数えた時刻。起動直後のまだ数えていないあいだは 0）、`rec`（目の撮影の録画 `rec_日時/` の数 `count` と大きさ `bytes`）、`calib_images`（`dev` のときに校正が残す目の画像がある `calib_日時/` の数と、その画像の大きさ）、`deleting`（消している途中の種類 `rec` / `calib_images`。なければ `""`）、`deleted`（起動してから最後に終わった消去。`kind`・消した数 `count`・`bytes`・消せなかったものがあればその最初のファイルとシステムの理由 `error`〔全部消せたら `""`〕・終わった時刻 `unix`。まだ無ければ `null`）。10 秒ごとと、消し終わったときに数え直す。このフィールドがない古い eyecam-rec もある |
| `pid` | int | デーモンのプロセス ID |
| `updated_unix` | number | 書いた時刻（UNIX 秒） |

各段の長さとラベルは `protocol_widen.txt` のとおり。合図のビープは eyecam-rec が鳴らす（パネルは鳴らさない）。

### ctl.sock

unix stream ソケット（0600）。接続して 1 行（`\n` 終わり）送ると、1 行返ってきて切れる。
接続してきた相手の uid が 1000 でなければ、何も返さずに切る。

**返事はすぐ返る**（ふだん数十 ms。映像を探している最中でも 100 ms 程度）。かぶるのやロックを待ってから返すことはない。
そして **返事が届いた時点で、status.json はもう新しい状態になっている**（`start` → `searching`、`stop` → `idle`）。

| コマンド | 返事 |
|---|---|
| `start` / `start <名前>` | `ok`（受け付けた。state は `searching` → `recording` → `idle` と進む）または `err <理由>`。名前を省くと `widen` |
| `stop` | `ok`（state はすぐ `idle` に戻る。録画中なら、そこまでのセッションを閉じて残し、meta.txt に `aborted=1`。`searching` 中なら取りやめ。校正中なら取りやめて何も保存しない）または `err <理由>` |
| `status` | status.json と同じ JSON 1 行（ふだんはファイルを読めば十分） |
| `calib wear` | `ok`（state は `calibrating` → `idle`。結果は `message` に「校正できた（かぶり）」か、`error` でやり直しの理由）または `err <理由>` |
| `calib user` | 同上。このかぶりの `calib wear` がまだなら `err 先に calib wear をしてね` |
| `live on` / `live off` | `ok`。ライブ処理（共有メモリ `live` の更新）のオン/オフ。既定はオン |
| `relearn` | `ok`（普段の目を覚え直す: 自動の基準線の覚え始め〔`WARMUP_S` = 30 秒〕を両目でもう一度する。status.json は `baseline` が `warming`・`warmup_remaining_s` が 30 から数え直しになる。もう覚えていた目は、新しい値を覚え終わるまで前の値をそのまま使い〔`calib_state` の 4 もそのまま〕、覚え終わったら 2 秒〔`RELEARN_RAMP_S`〕かけて新しい値に移る。覚えている途中にもう一度送ると、新しい覚え始めだけやり直す〔前の値は使い続ける〕。まだ覚えていない目〔かぶってすぐなど〕は、かぶり直したときと同じく最初から覚え、`calib_state` の 4 が落ちる）または `err <理由>`。かぶり直しと違って、このかぶりの `calib wear` の値（`calib_state` の 1）、`calib.json` と履歴（書き換えない）、目ごとに覚えた形（レンズの縁・探す範囲・虹彩の半径・閉じた目の見分け）、ふだんの視線の上下、瞳孔の左右の見比べはそのまま。覚え直している 30 秒も、前の値のある目は `eye_lid`・`eye_wide`・`eye_squint` がふだんどおり出る（前の値のない目は、ほかの覚え始めと同じく `eye_wide`・`eye_squint` が 0。まばたきはどちらも出る）。`idle` で目の映像が来ているときだけ: ライブ処理がオフなら `err 目の値を出していないので、普段の目を覚え直せない`、映像が来ていなければ `err 目の映像が来ていないので、普段の目を覚え直せない` |
| `glint template` | `ok`（どの状態でも。次に瞳が 1 秒動かない間に、両目ともグリントの型を取り直す。それまでは今の型のまま。ライブの値のグリントの部分の `template_id` が 1 増え、ずれは 0 から。パネルは `pupil_slip_correction` がオンのとき、目を合わせ終わる〔真ん中を合わせ直す〕たびに送る） |
| `glints on <秒>` | `ok` または `err glints on の秒数は 1 から 60 で`。グリントを追うのを、いまからその秒数のあいだオンにする（settings.json の `glints` が false でも。前の `glints on` は置き換わる）。**どの state でもすぐ受け付けてすぐ返る**。frameeyeosc は gaze_source "pupil"（瞳の位置）のあいだと、視線のズレを測っているあいだ、数秒ごとに送り直す（送り直しが止まれば、その秒数で止まる）。そのあいだ、共有メモリのグリントの点の部分と、録画の `glints.csv` が書かれる。status.json の `glints` は、設定を読み直したとき（数秒ごと）に true になる |
| `preview on` / `preview off` | `ok`。パネルの目のプレビューの映像（下の「目のプレビュー」）。**どの state でもすぐ受け付けてすぐ返る**。`on` は 3 秒だけ効くので、映像を見ているあいだは 1 秒ごとに送り直す（送り直しが止まれば、フレームが来ていなくても 3 秒で止まる）。`off` ですぐ止まる。run フォルダが tmpfs でなければ `on` は `err 目のプレビューは、メモリの上のフォルダ（tmpfs）にしか書かないよ` |
| `set widen_sensitivity <0〜1>` | `ok` または `err widen_sensitivity は 0 から 1 の数で`。見開きの感度（下の「見開きの感度」）。**どの state でもすぐ受け付けてすぐ返る**（スライダーを動かしながら送ってよい）。すぐにライブの値に効き、`~/.config/eyecam/settings.json` に保存される（新しいファイルに書いて rename）。次に起動したときもその値。保存できなければ `err 保存できなかった: …` |
| `set lid_veto on` / `set lid_veto off` | `ok` または `err lid_veto は on か off で`。まぶたの拒否権（下の「まぶたの拒否権」）。**どの state でもすぐ受け付けてすぐ返る**。すぐにライブの処理に効き（次のフレームから）、`~/.config/eyecam/settings.json` の `lid_veto` に保存される（ほかのキーはそのまま。新しいファイルに書いて rename）。返事が届いた時点で status.json の `lid_veto.on` はもう新しい値。保存できなければ `err 保存できなかった: …` |
| `delete rec` / `delete calib_images` | `ok`（消し始めた。返事が届いた時点で status.json の `stored.deleting` はもうその種類で、終わると `""` に戻って `stored.deleted` に結果が入る）または `err <理由>`。データのフォルダの目の撮影の録画（`rec_日時/` をまるごと）か、校正のフォルダ（`calib_日時/`）の目の画像（`eye_L.raw`・`eye_R.raw`・`headers.bin`・`lock_dump.bin` だけ）を消す（下の「保存してるデータ」）。**どの state でもすぐ受け付けてすぐ返る**が、`searching` / `recording` / `calibrating` のあいだは `err 録画や校正のあいだは消せないよ`、ほかの消去の途中は `err 消しているところ（終わるまで待ってね）`。消しているあいだは `start` / `calib …` を `err 保存してるデータを消しているところ（終わるまで待ってね）` で断る。種類がほかの言葉なら `err delete は rec か calib_images で` |
| `set source auto` / `set source dsp` / `set source grab` | `ok` または `err source は auto か dsp か grab で`。バッファのもらい方（下の「settings.json」の `source`）。`~/.config/eyecam/settings.json` の `source` に保存して（ほかのキーはそのまま。`auto` は既定なのでキーを消す）、すぐにその設定で動く（`--source` を付けて起動していても、この起動のあいだは送った方。次の起動では `--source` が勝つ）。その設定で今選ぶ道（`auto` なら使える eyecam-grab があれば grab、なければ dsp）が、いまバッファをもらっている道と違えば、**バッファを手放してもらい直す**（tracker や dsp_service が切れたときと同じ道で、`waiting_fds` → `idle`。そのあいだ、ふつうは数秒、目のカメラの値は止まる）。同じなら保存するだけでバッファはそのまま。バッファを待っているあいだ（`waiting_fds`、`error` で取り直しを待つあいだ）は、設定が変わっただけでも待ち直す。もらい直すときは、返事が届いた時点で status.json は `state` が `waiting_fds`・`message` が `映像のもらい方を変えた`・`source_setting` が新しい値になっている。録画・校正のあいだ（`searching` / `recording` / `calibrating`）は `err 録画中` / `err 校正中` で断る（何も変えない）。保存できなければ `err 保存できなかった: …`（何も変えない） |
| `driftlog on` / `driftlog on <stem>` / `driftlog off` | `on` は `ok <ファイルのパス>`（例 `ok /home/steamos/eyecam/drift/drift_2026-10-12_13-00-00.csv`）。`<stem>` はパネルの目のログの名前 `eyes_YYYY-MM-DD_HH-MM-SS` だけで、ファイルは `<stem>.eyecam.csv`（例 `ok /home/steamos/eyecam/drift/eyes_2026-10-12_14-03-09.eyecam.csv`）。その形でない名前は `err ドリフトの記録の名前は eyes_YYYY-MM-DD_HH-MM-SS の形で`。ファイルが作れなければ `err ドリフトの記録を始められなかった: …`。`off` は `ok`（記録していなくても）。調査用のドリフトの記録（下の「ドリフトの記録」）。**どの state でもすぐ受け付けてすぐ返る**。`on` は毎回新しいファイルを作る（書いている途中のファイルは閉じる） |

`<名前>` は `~/eyecam-src/protocol_<名前>.txt` のこと。英数字・`_`・`-` だけで 1〜32 文字（それ以外は `err プロトコル名に使えない文字がある`）。

| state | `start` / `calib …` | `stop` | `live on/off` |
|---|---|---|---|
| `waiting_fds` | `err まだバッファを受け取ってない`（予約はしない。grab のあとで送り直す） | `err 録画していない` | `err まだバッファを受け取ってない`（`relearn` も） |
| `idle` / `error` | `ok`。ファイルが無ければ `err プロトコルが見つからない: protocol_<名前>.txt` | `err 録画していない` | `ok` |
| `searching` / `recording` | `err 録画中` | `ok` | `err 録画中`（`relearn` も） |
| `calibrating` | `err 校正中` | `ok` | `err 校正中`（`relearn` も） |

`set widen_sensitivity` と `set lid_veto` と `preview on` / `preview off` と `driftlog on` / `driftlog off` と `delete …` は上の表に関係なく、どの state（`waiting_fds` も）でも答える（`delete` は録画中・校正中は断る）。
`set source` は `waiting_fds` / `idle` / `error` で受け付け、`searching` / `recording` では `err 録画中`、`calibrating` では `err 校正中` で断る。`delete` の途中でも受け付ける（バッファとデータのフォルダは関係がないので。もらい直したあとも、消し終わるまで `start` / `calib …` は断る）。

そのほかの返事: `err 知らないコマンド`、`err 応答がない`（10 秒以内に処理されなかった。ふつうは起きない）。

### 中身なしで試す（`--fake`）

```sh
~/eyecam-src/target/release/eyecam-rec --fake --run-dir /tmp/eyecam-fake
```

fd も root もカメラも使わず、ファイルも書かずに、status.json と ctl.sock を本物と同じ形式で動かす。
5 秒 `waiting_fds` → `idle`。`start` で 2 秒 `searching` → 既定プロトコル（または `start <名前>` のプロトコル）の段を実時間で
`recording`（fps は 90 固定、`locked` は true、ビープなし）→ `idle`。`stop` も本物と同じ（すぐ `idle`、`last_session_aborted` が true）。
`calib wear` / `calib user` も本物と同じ段を実時間で `calibrating` して、終わると `calib_state` が立つ（wear 前の `calib user` は断る）。
`baseline` は `idle` になってから 30 秒 `warming`（`warmup_remaining_s` が減っていく）→ `ready`（`calib_state` に 4）。
`calib_saved` は fake の `calib wear` が終わると true（そのときは `baseline` もすぐ `ready`）。
`--fake-search not_worn|no_video|one_eye` を付けると映像が見つからない状態を作れる: ライブ処理がオンの `idle` と、`start` / `calib` の
`searching` / `calibrating` が `locked` false・`search` がその理由（と、それに合う `message`）のまま進まない（`stop` で `idle` に戻る）。
`not_worn` のときは `prox` が 9.5。`search_detail` は、見つかっているときは候補 8・90 回/秒・8 スロット・両目、`not_worn` は候補 0
（`no_candidates`）で変化 0 ブロック、`no_video` は候補 0 で変化 3 ブロック、`one_eye` は候補 4・4 スロット（`one_eye`）。
`--fake-calib L|R|LR` を付けると、fake の `calib wear` がその目なしで通る（`L` / `R`）か、失敗して `error` になる（`LR`）。
`--fake-camfps N` でカメラの速さ（`cam_fps`。見えているときだけ）を変える。fake の校正の枚数（N fps での普段の段 5.4 秒と、要る数）も
それに合わせ、60 未満で失敗すると本物と同じく「。カメラの映像が毎秒 N 枚しか届いていない」が付く。
`last_calib` は fake の `calib wear` が終わると、作った数字で入る（`--fake-calib` の目は瞳が 12 フレームで位置が `null`）。
`set widen_sensitivity` は status.json の `widen_sensitivity` に、`set lid_veto` は `lid_veto.on` に出るだけで、settings.json には書かない（`dev` だけは本物と同じく settings.json から読んで出す）。
`set source` も settings.json には書かず、本物と同じく `source_setting` を変えて、道が変わるなら 2 秒 `waiting_fds` に戻る（`source` と `grab_state` は、その Frame に本当に入っている eyecam-grab で決まる）。録画・校正のあいだは本物と同じく断る。
共有メモリ `live` は作らない。`preview on` / `off` には `ok` と答えるが、映像は作らない（`preview` は false のまま）。
`stored` は `--out` のフォルダ（省くと `~/eyecam`）を本物と同じく数えて出す（読むだけ）。`delete …` には本物と同じく答えて `stored.deleted` に消すはずだった数を出すが、何も消さない。
終了すると `state: "stopped"` を書く。`--run-dir` を省くと本物と同じ `/run/user/1000/eyecam/` を使う（本物の `--serve` と同時には動かせない）。

## ライブ処理（目の開き・見開き・細め・瞳孔）

`--serve` は、バッファを持っていてライブ処理がオン（`live on`、既定）なら、録画していないときも目の映像をつかみ続けて、
両目のフレームを毎回（ふつう 90 Hz）処理し、結果を共有メモリ `/run/user/1000/eyecam/live` に書く。frameeyeosc はそれを読むだけ。
処理は解析エージェントの Python 試作（`analysis/feat2.py`・`mapping.py`・`xwear.py`）の Rust への移植で、
`src/vision.rs`（OpenCV 相当の画像処理）・`src/feat.rs`（特徴量）・`src/live.rs`（出力と校正）・`src/livesvc.rs`（スレッド）にある。

- 処理スレッドは大きいコア（`cpu_capacity` が最大の 3/4 以上：このヘッドセットでは cpu2〜7）に固定し、nice 10 で動く
- 1 フレーム（片目）あたり A720 で約 1.1 ms、X4 で約 0.8 ms。両目 90 Hz で約 0.2 コア（`live_ms` で見られる）
- 処理が追いつかないときは、溜めずにフレームを捨てる
- **カメラの速さはいつも 90 fps とは限らない**（Valve のアイトラッカーが決める。72・80・120、ヘッドセットによっては 15）。
  そこで時間に関わるものはすべて秒で持ち、フレームの時刻から測ったカメラの速さ（直近 31 間隔の中央値を毎秒の整数に丸めたもの。
  最初の数枚は 90）でフレーム数に直す。以下の「N フレーム」は 90 fps でのもので、90 fps ではフレーム数で決めていたころと結果は
  まったく同じ（開発者の録画で出力の CSV がバイト単位で同じ）。遅いときの最小は、閉じの判定と目安を忘れるのと見開きの 100 ms が 2 フレーム、
  まぶたの中央値が 3 フレーム。長い中央値（虹彩の半径 30 秒・開いた目の箱 60 秒・瞳 20 秒・いつもの視線 60 秒）は毎秒約 45 個
  （90 fps で 1 フレームおき、45 fps 以下は毎フレーム）、基準線の 30 秒と追従の時定数（皮膚の線 30 秒・開き 20 秒）も秒のまま
- 瞳の探し方は試作（`--compat`）から次の点だけ変えている（2026-10。どれも開発者の録画での精度は変わらない。下の「精度」）:
  - 探す枠の左端（x の小さい側。**両目とも耳側**。目を外へ向けると瞳はこちらへ、内へ向けると大きい x 側のレンズ端の黒い帯へ動く。
    0.7.6 までは鼻側と書いていたが逆だった）を、かぶりごとにレンズ端と同じ列の平均から決める: 耳側の暗い部分が終わる所 − 10 px を
    100〜186 に収める（試作は 186 固定。開発者の録画ではどれも 183〜186）。目がこの暗い部分の近くに写る人でも、枠が一緒に動く。
    終わる所は、虹彩の側（x = 196）から耳の方へ明るい列（平均 40 以上）をたどって最初に暗い列に当たった所（x = 196 から 4 列が暗ければ 186 のまま）。
    その先に明るいもの（暗い部分の向こうの照らされた肌など）があっても、その間の暗い部分まで枠に入れない
  - 枠の左端に触れた塊も捨てない。ただし、左向きの光線の 4 割以上で瞳の縁が見つかったときだけ瞳にする（枠で切れた暗い影は落ちる）
  - 暗い塊を点の高い順に 3 つまで確かめる。前の瞳の近くの塊が全部だめなら、目安なしでもう一度探す（目安から 40 px 以上離れた塊だけ）。
    中心がレンズ端より先になる瞳は取らない
  - 瞳が 10 フレーム（0.11 秒）続けて見えなかったら、探す目安（前の瞳の位置）を忘れる（間違った塊を 1 回拾うと、本物の瞳が何秒も見つからなくなることがあった）
  - 目安なしで見つけた瞳（目安を忘れた後と、目安なしの探し直し）は、虹彩の箱が明るくなくても、閉じたまぶたのしわと同じ確かめをする
    （開いた目の瞳の 0.45〜1.3 倍の大きさ・同じくらい暗い・縁の 5 割以上が見える）。閉じかけたところで目安を忘れると、まつげや
    まぶたの線の小さな塊を瞳と取り、その周りの暗いまつげで箱が暗くなるので、閉じる段のあいだずっと開いていることになっていた
  - 枠の中（`x_min` から右）で瞳が見つからなかったフレームだけ、左端を耳の方へ最大 24 px 広げてもう一度探す（広げた探索。2026-10-12）。
    寝転ぶと映像が暗くなって `x_min` が内に寄り、瞳は外へ動くので、右目の瞳が枠の左端で切れて見えなくなっていた（指示どおりの録画で、
    開いている段で瞳が見えた割合 座って 0.66・仰向け 0.39・右を下に横向き 0.09。横向きでは最後の瞳の所の箱で閉じたと読み、開いている目を 6 秒閉じていた）。
    `x_min` そのものを 10 px 外にすると寝転んだときは見えたが、`x_min` は虹彩の箱・まぶたの範囲・端で保持の基準でもあるので、箱に暗い部分が
    入って座っているときのまばたきを落とした（自由に使った録画の短い閉じ 1042 → 1002、7 秒の誤った閉じが 1 つ増えた）。そこで `x_min` は変えずに、瞳を探すところだけ広げる:
    - 広げた左端（`search_x_min`）は `x_min` から始まる。見つかった瞳の耳側の縁が 16 px 以内に来たら縁 − 16 px まで、縁の近くで瞳を見失ったとき
      （または、枠の端で切れた塊が楕円にはなったのに瞳の縁が見えずに捨てたとき）は一度に `x_min` − 24 px まで広げる（100 より外にはしない）。
      瞳の耳側の縁が `x_min` から 16 px 以上内に見えているあいだは、毎秒 4 px ずつ `x_min` に戻る
    - 広げた探索で取るのは、耳側の縁が `x_min` + 16 px より外にある瞳だけ（それより内の瞳は今までどおり枠の中の探索のもの。広げた探索も
      そこまでの塊しか見ない）。さらに開いた目の瞳らしいこと: 光線の 5 割以上で縁が見える、b/a 0.5 以上、大きさがいつもの 0.6〜1.3 倍、
      中がいつもより 10 階調以上明るくない（いつもの瞳がまだわからないかぶりの最初は、半径 8〜45 px）
    - Valve の開き具合があれば、0.6 以上のときだけ広げた探索をする（なければ、1 秒以内に見えた前の瞳から 40 px 以内の瞳だけ）。閉じかけたまぶたの下の
      瞳やまつげを取ると、箱を測る位置が暗い端に動いて閉じを落とすため（入れる前は 10/9 16:37 の 0.4 秒の閉じを、開き具合 0.26 で取った瞳で落とした）
    - 取らなかった瞳は、見つからなかったのと同じ扱い（まぶたと箱は最後の瞳の所で測る）。虹彩の箱とまぶたの範囲は `x_min` から右のまま（暗い部分へは広げない）。
      端で保持も `x_min` が基準のまま: 広げた探索で見つけた瞳を見失えば、その縁は `x_min` より外なので「枠の端で見失った」になる
    - 枠の中で瞳が見つかるフレームは何も変わらない（`--no-ext-search` で切ると、出力が 428279d とバイト単位で同じ）。手間は、広げているあいだの
      前処理の 24 列と、瞳のないフレームの 2 回目の探索のぶん増える（Frame のユーザー時間で、横向きの録画 +25%、座った自由な録画 +5%）。
      結果は下の「枠の外の瞳（広げた探索）」
  - 枠の中の探索（暗い塊 3 つ）で部分的な瞳（光線の割合 `vis` が 0.7 未満、前のフレームの瞳が探し直しの瞳なら 0.97 未満）しか
    見つからなかったフレームと、ほかのどの探索（目安なしの探し直し・広げた探索・暗い側の探索）でも瞳が見つからなかったフレームだけ（こちらは最後に）、
    塊のしきい値を枠のいちばん暗いところ +18、+16、+10 の順
    （前のフレームの探し直しの瞳を出したしきい値を先に。`feat::FALLBACK_BLOB_LEVELS`）にし、光線の段差を 14 → 9 にしてもう一度探す（探し直し）。
    耳側を見ると虹彩が瞳と同じくらい暗くなり、いつものしきい値では瞳の芯だけか影とつながった塊になり、段差 14 では鼻側の光線しか通らなかった
    （考え方とこの数字は、提案した人が自分の録画で決めたもの。結果は下の「探し直しの瞳」）
    - 取るのは、広げた探索と同じ大きさ・暗さの確かめ（開いた目の瞳の 0.6〜1.3 倍・中がいつもより明るくない）に通った瞳。部分的な瞳は、
      `vis` 0.9 以上の探し直しの瞳でだけ置き換える（`feat::WHOLE_PUPIL_VIS`）。`vis` 0.5 未満のまばらな瞳は、0.9 以上がなければ 0.5 以上でいちばん高いもので置き換える
    - 探し直しの瞳の輪郭（眼球の視線用）は、その楕円そのもの。床・くぼみ・帯の測り直し（`OUTLINE_FLOOR` など）は、段差 9 だと耳側の虹彩の縁を瞳の縁と取るため使わない
    - どの探索でも見つからなかったフレームの `vis` 0.9 未満の探し直しの瞳（一部しか見えない瞳。細めた目・半目）は、まぶたと箱には使うが（見開きにはしない。まわりで測ったまぶたは皮膚の線が高く出る）、開いた目の瞳の大きさ・暗さ・丸さ、虹彩の半径、開いた箱の明るさは
      覚えず、視線（共有メモリのグリント・形の部分）・瞳の大きさ・視線キャプチャの開き判定にも使わない。最後の「一部ではない」瞳から 40 px より離れたものは取らない
      （閉じたあとのまつげの線を拾い、その周りの箱で開いた目を閉じたと読んでいた。`live::FALLBACK_PARTIAL_NEAR_PX`）
    - 閉じたと読んでいるあいだと、瞳のないまま 0.3 秒たったあとは、0.1 秒に 1 回だけ探し直す（`live::FALLBACK_IDLE_S`、`FALLBACK_PROBE_S`。瞳のないフレームの手間のため）
  - 上まぶたの「瞳が欠けずに見えている」（上の探し直しと、上まぶたの線を瞳の中心より下に取らない決まり。`UPPER_WHOLE_VIS`）は、64 本の光線の 75% 以上に加えて、真上から ±30° の光線（11 本）の 75% 以上が届いたときも含める（`feat::UPPER_RAYS_DEG`、2026-11-28。考え方は提案した人から: 耳側の虹彩が暗い瞳は横の光線が通らないが上は届く。その人の暗い場面の録画の右目で、開いた目が細めと読まれていた）。開発者の録画 7 本と 2 人目のテスターの録画では、送る値はほぼ変わらない（10-17 の左目だけ、まぶた 0.006・細め 0.033 以内の差）
  - 光線の届く距離は塊の半径 r0 の 1.9 倍までで、あてはめた楕円の長半径がそれより長いものは取らない（ライブの規則だけ。`feat::RAY_REACH`）。
    片側の光線だけの短い弧から外挿した、瞳の 2〜4 倍の楕円を落とす

### 共有メモリ `live`（frameeyeosc との約束）

- パス: `/run/user/1000/eyecam/live`（`--run-dir` の中）。ファイルのモードは 0644、ディレクトリは 0700（同じ uid だけ読める）
- 中身: 先頭 200 バイトに下の構造体（リトルエンディアン、`#[repr(C)]`、パディングは表のとおり）。ファイル自体は 4096 バイト
- 読み方: `O_RDONLY` で開いて `mmap(PROT_READ, MAP_SHARED)`。**書かないこと**
- 一貫した読み取り（seqlock）: `seq` を読む（奇数なら書いている途中なので読み直す）→ 構造体をコピー → もう一度 `seq` を読み、
  変わっていたら読み直す。C++ なら `std::atomic_ref<uint32_t>` で acquire 読み、コピーのあとに acquire フェンス
- 確かめること: `magic == 0x4D435945`（バイト列 `"EYCM"`）、`version == 1`、`struct_size >= 200`。版が違えば読まない
- 2026-11 から、200 バイトのあとにグリントの部分を足している（`struct_size` は 304、`version` は 1 のまま。200 バイト
  だけ読む読み手はそのまま動く）。`struct_size >= 304` かつ 200 の `glint_version` が 1 以上のときだけ読む
- 2026-11 から、さらにそのあとに瞳の形の部分を足している（`struct_size` は 344、`version` は 1 のまま。304 バイトまでの
  中身は前と 1 バイトも変わらない）。`struct_size >= 344` かつ 304 の `shape_version` が 1 以上のときだけ読む（2 は楕円の中身だけが違う）
- 2026-11 から、さらにそのあとに下まぶたの部分を足している（`struct_size` は 360、`version` は 1 のまま。344 バイトまでの
  中身は前と 1 バイトも変わらない）。`struct_size >= 360` かつ 344 の `lower_version` が 1 以上のときだけ読む
- 2026-12 から、さらにそのあとに虹彩の部分を足している（`struct_size` は 376、`version` は 1 のまま。360 バイトまでの
  中身は前と 1 バイトも変わらない）。`struct_size >= 376` かつ 360 の `iris_version` が 1 以上のときだけ読む。
  試作: 読むのはパネルの「IPD を測る」だけ（frameeyeosc 本体は読まない）。ベータに入れる前に中身が変わるかもしれない
- 2026-12 から、さらにそのあとにグリントの点の部分を足している（`struct_size` は 656、`version` は 1 のまま。376 バイトまでの
  中身は前と 1 バイトも変わらない）。`struct_size >= 656` かつ 376 の `points_version` が 1 以上のときだけ読む。
  読むのは frameeyeosc の gaze_source "pupil"（瞳の位置。グリントの組からヘッドセットのずれを出す）と視線のズレの測定だけ
- 2026-12-21 から、さらにそのあとに虹彩の縁の基準の部分を足している（`struct_size` は 672、`version` は 1 のまま。656 バイトまでの
  中身は前と 1 バイトも変わらない）。`struct_size >= 672` かつ 656 の `limbus_version` が 1 以上のときだけ読む。
  読むのはパネルの「IPD を測る」だけ
- 鮮度: 各目の `t_mono_ns` と `CLOCK_MONOTONIC` の差で判断する（例: 100 ms より古ければ使わない）。`valid == 0` の目は使わない。
  eyecam-rec が終わると `live = 0` と `valid = 0` を書く。落ちたときは書かれないので、鮮度で判断してね
- 書き手が入れ替わったか: `writer_pid` / `writer_start_ns`
- **ファイルは eyecam-rec が動いている間ずっと 4096 バイトのまま**で、縮めたり切り詰めたりはしない（mmap している側が SIGBUS に
  ならないように）。eyecam-rec が起動するときは、同じディレクトリに新しいファイルを作って中身を用意してから `rename` で置き換える
  ので、前の eyecam-rec のファイルを mmap したままの読み手も、古い inode をそのまま読み続けられる（中身はもう更新されない）。
  読み手は `writer_start_ns` が変わったか、鮮度が切れたら、開き直してね（`stat` の inode が変わっていれば新しいファイル）

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u32 | `magic` | `0x4D435945`（"EYCM"） |
| 4 | u32 | `version` | 1。並びや意味を変えたら上げる |
| 8 | u32 | `struct_size` | 672（グリント・瞳の形・下まぶた・虹彩・グリントの点・虹彩の縁の基準の部分を足す前の eyecam-rec は 200 / 304 / 344 / 360 / 376 / 656） |
| 12 | u32 | `writer_pid` | eyecam-rec のプロセス ID |
| 16 | u64 | `writer_start_ns` | eyecam-rec が起動した時刻（`CLOCK_MONOTONIC` の ns） |
| 24 | u32 | `seq` | seqlock。書いている間は奇数 |
| 28 | u32 | `calib_state` | ビットの和: 1 このかぶりで `calib wear` した / 2 ユーザー校正済み / 4 自動の基準線ができた（status.json と同じ） |
| 32 | u64 | `t_mono_ns` | どちらかの目の最新フレームの撮影時刻（`CLOCK_MONOTONIC` ns） |
| 40 | u64 | `t_cam_raw_ns` | 同じフレームのカメラのタイムスタンプ（`CLOCK_MONOTONIC_RAW` ns） |
| 48 | u32 | `recalib_suggested` | 今は常に 0（互換のため残している） |
| 52 | u32 | `live` | 1 ならライブ処理中（バッファあり・`live on`） |
| 56 | eye[2] | `eyes` | 左（56）、右（128）。各 72 バイト、下の表 |

各目（`eyes[0]` = 左目、`eyes[1]` = 右目。解剖学的な左右。オフセットは目の先頭から）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u64 | `t_mono_ns` | この目の最新フレームの撮影時刻（`CLOCK_MONOTONIC` ns。カメラの `MONOTONIC_RAW` から、毎秒測る差で換算） |
| 8 | u64 | `t_cam_raw_ns` | そのフレームのカメラのタイムスタンプ（`CLOCK_MONOTONIC_RAW` ns） |
| 16 | u64 | `frame_count` | この目で処理したフレーム数（eyecam-rec 起動から） |
| 24 | u32 | `valid` | 1 なら下の値はこのフレームのもの（瞳、閉じたまぶた、まぶたのどれかが見えた）。0 なら使わない |
| 28 | u32 | `closed` | 1 なら目を閉じている |
| 32 | f32 | `eye_lid` | VRCFT の目の開き: 0 閉じ、0.75 普段の開き（自動の基準線）、1 しっかり見開き |
| 36 | f32 | `eye_wide` | 見開き 0..1（既定の感度 0.5 で、基準線から見開きの幅の 32.5% までは 0、60% で 0.5、87.5% で 1。0.3 を超えるのは 0.5 超えが 100 ms 続いてから） |
| 40 | f32 | `eye_squint` | 細め 0..1（視線の上下による開きの変化を補正した開きから） |
| 44 | f32 | `pupil_ratio` | 瞳孔の直径 / 虹彩の半径。明るいところで約 0.6、暗いところで約 1.05 |
| 48 | f32 | `pupil_mm` | `pupil_ratio` × 5.9 mm（虹彩の直径を 11.8 mm と仮定） |
| 52 | f32 | `pupil_dilation` | その人の瞳孔の範囲の中での 0..1（測ってなければ 0.6〜1.05 で） |
| 56 | f32 | `confidence` | 0..1。瞳・まぶたがどれだけ見えたか × 基準の状態（基準線ができていて見開きの幅の履歴あり 1.0、履歴なしで仮の幅 0.7、基準線を覚えている途中 0.3） |
| 60 | f32 | `skin_up` | デバッグ用の生の特徴: 瞳の中心 − 上まぶたの皮膚の線（虹彩の半径単位） |
| 64 | f32 | `aperture` | デバッグ用: 下まぶた − 上まぶた（虹彩の半径単位） |
| 68 | u32 | （予約） | 0 |

グリントの部分（`struct_size` が 304 以上のとき。目の値と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 200 | u32 | `glint_version` | 1（0 なら書いていない） |
| 204 | u32 | （予約） | 0 |
| 208 | glint[2] | `glint` | 左（208）、右（256）。各 48 バイト、下の表 |

各目のグリント（オフセットはその目の先頭から。px は上下を直した 400×400 の画像で、x は右、y は下が ＋）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u32 | `flags` | ビットの和: 1 このフレームに瞳がある / 2 ずれをこのフレームから出した（でなければ前の値のまま） / 4 型がある |
| 4 | u32 | `template_id` | 使っている型の番号（0 = まだない。新しい型ごとに 1 ずつ増え、ずれは 0 からやり直し） |
| 8 | u64 | `template_mono_ns` | その型を取った時刻（`CLOCK_MONOTONIC` ns） |
| 16 | f32 | `pupil_x` | 瞳の中心（px。瞳がないときは NaN） |
| 20 | f32 | `pupil_y` | |
| 24 | f32 | `slip_x` | グリントの型からのずれ = 型を取ってからのヘッドセットのずれ（px） |
| 28 | f32 | `slip_y` | |
| 32 | u32 | `matches` | このフレームで型と合ったグリントの数 |
| 36 | u32 | `since_good` | ずれを最後に出してからのフレーム数 |
| 40 | u32 | `glints` | このフレームで見つけたグリントの数 |
| 44 | u32 | （予約） | 0 |

瞳の形の部分（`struct_size` が 344 以上のとき。目の値・グリントの部分と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 304 | u32 | `shape_version` | 2（0 なら書いていない。2026-11-15 からの 2 は下の楕円が視線用の瞳の輪郭。1 は瞳そのものの楕円で、並びは同じ） |
| 308 | u32 | `flipped` | ビットの和: 1 左目、2 右目の最新の画像を上下に反転して（センサーの向きから正立に直して）処理した |
| 312 | shape[2] | `shape` | 左（312）、右（328）。各 16 バイト、下の表 |

各目の瞳の輪郭（グリントの `pupil_x` / `pupil_y` と同じ画像。瞳がないフレーム（グリントの `flags` に 1 が入っていない）と輪郭が
取れなかったフレームでは NaN、その目の最初のフレームまでは 0）。輪郭は瞳と同じ 64 本の光線で、外側の帯がほかの光線のふだんの明るさより
暗い光線（瞳の縁にグリントが乗ってまわりが灰色に残ったところ、まぶたやまつ毛）だけ、ふだんの明るさから瞳までの段差の 3 割下を基準に縁を
探し直して当てはめた楕円。瞳そのもの（大きさ・中心・まぶた）は前のままの当てはめを使う:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | f32 | `a` | 瞳の楕円の長い方の半径（px） |
| 4 | f32 | `b` | 短い方の半径（px、`a` 以下） |
| 8 | f32 | `angle_deg` | 長い軸の向き（度。+x から +y の向きに測る。0 以上 180 未満） |
| 12 | f32 | `vis` | 縁に届いた光線の割合（0..1。まぶたやまつ毛で隠れた分が減る） |

下まぶたの部分（`struct_size` が 360 以上のとき。目の値と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 344 | u32 | `lower_version` | 1（0 なら書いていない） |
| 348 | u32 | （予約） | 0 |
| 352 | f32[2] | `lower_lid` | 下まぶたの持ち上がりの試作（左 352、右 356）。0 ふだん〜1 持ち上がった（笑顔や細めで頬に押し上げられた下まぶた。live.rs の `LowerLid`）。settings.json の `lower_lid` が false（既定）なら NaN。ふだんの高さを覚えるまでは 0 |

虹彩の部分（`struct_size` が 376 以上のとき。目の値と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 360 | u32 | `iris_version` | 5（0 なら書いていない。1 は 2026-12-18 まで: `iris_r` はふだんの探し方の瞳だけ。2 は同じ日のうち: 虹彩の縁の光線はいちばん強く明るくなるところを取っていた。3 は 2026-12-20 まで: 虹彩を出て最初に明るくなるところ。4 は 2026-12-21 まで: それより手前のもっと弱い明るくなりかたのほうが走る虹彩の半径に近ければ、そちら。5 からは、その 2 つの決まりで組が違うときは、走る虹彩の縁の半径（`limbus_ref`）に近いほう） |
| 364 | u32 | （予約） | 0 |
| 368 | f32[2] | `iris_r` | このフレームで測った虹彩の半径（px。グリントの `pupil_x` / `pupil_y` と同じ画像。左 368、右 372）。ふだんの探し方か、広げた探し方（窓の端より耳側）で瞳がまるごと取れて、虹彩の縁の光線が 4 本以上そろったフレームだけ（live.rs の `measured_limbus_r`。IPD ダイヤルを目より狭くすると目が画像の耳側の暗がりに入り、広げた探し方でしか瞳が見つからない。虹彩の半径の推定値は、ふだんの探し方のフレームだけで出すまま）。ほかのフレームでは NaN。半径は光線の中央値ではなく、いちばん大きくまとまった組から出す（feat.rs の `IRIS_GROUP_SHARE`。IPD ダイヤルが目より狭いと、まぶたの縁まで届いた光線が中央値を引っぱっていた）。パネルの IPD の目安が、目とカメラの距離をここから出す |

虹彩の縁の基準の部分（`struct_size` が 672 以上のとき。目の値と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 656 | u32 | `limbus_version` | 1（0 なら書いていない） |
| 660 | u32 | （予約） | 0 |
| 664 | f32[2] | `limbus_ref` | 走る虹彩の縁の半径（px。左 664、右 668。live.rs の `LIMBUS_REF_S`）。虹彩の縁の 2 つの決まり（feat.rs の `LIMBUS_RISE_FLOOR`）が同じ組を出したフレームの `iris_r` だけから覚える。まだなければ NaN。虹彩の半径の推定値（`r_used`）は縁より外の明るいところに乗ることがあるので、こちらを別に持つ。パネルの IPD の目安は、`iris_r` がこれに近いフレームだけを使う |

グリントの点の部分（`struct_size` が 656 以上のとき。目の値・グリントの部分と同じ更新で、同じフレームのもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 376 | u32 | `points_version` | 1（0 なら書いていない） |
| 380 | u32 | （予約） | 0 |
| 384 | points[2] | `points` | 左（384）、右（520）。各 136 バイト、下の表 |

各目のグリントの点（オフセットはその目の先頭から。グリントの `pupil_x` / `pupil_y` と同じ画像）。グリントを追っているとき
（settings.json の `glints`、`glint template` のあと、または `glints on <秒>` が切れていないあいだ）に瞳があったフレームだけ、
そのフレームで見つけたグリントを明るい順に全部（最大 10 個。下の「グリント」の探し方のまま。録画の `glints.csv` の `g0`〜`g9` と同じもの）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u32 | `flags` | 1 ならこのフレームでグリントを探した（`count` と `points` はこのフレームのもの）。0 なら探していない（`count` は 0） |
| 4 | u32 | `count` | `points` に入っているグリントの数（0〜10） |
| 8 | f32 | `r_used` | 使っている虹彩の半径（px。ライブ処理の今の値。録画の `glints.csv` の `r_used`。まだなければ NaN）。「瞳の近く」をこれで測る |
| 12 | f32 | `pupil_vis` | このフレームの瞳の縁に届いた光線の割合（0..1。`glints.csv` の `pupil_vis`。瞳がなければ NaN） |
| 16 | f32[10][3] | `points` | グリントごとに x・y（px）・面積（px）。明るい順。`count` より後ろは NaN |

グリントは瞳の近く（虹彩の半径の 1.3 倍以内）の小さな明るい点（9×9 のオープニングとの差が 40 より大きく、120 より明るい、
120 px 以下）。型は、瞳が 1 秒動かなかった（3 px 以内）間に 4 割以上のフレームで見えた場所（3 か所以上）。その間の瞳が、ふだん見ている所（直近 20 秒の瞳の中央値。5 秒たまってから）から 6 px 以内のときだけ取る。起動のあと最初に、`glint template`
を受けたあとと、かぶり直したあとに取る。毎フレーム、前のずれ（＋ 瞳の動きの 0.2 倍）の所に型を置いて 3.5 px 以内のグリントを
合わせ、2 つ以上合えばその中央値のずれ。前から 4 px より大きく飛ぶものは使わない（グリント 1 つ分ずれた合わせ違い）。0.3 秒
合わなければ、模様ごと探し直して前のずれに一番近いもの

値の性質:

- どの値も 1 フレームごとの特徴量の **直近 5 フレーム（55 ms。遅いカメラでは 3 フレーム）の中央値**（外れ値よけ）から計算していて、それ以上のなめらかにする処理はしていない
  （EMA などは frameeyeosc 側で）。瞳孔は見えなかったフレームでは直前の値のまま
- `closed` の判定は校正なしで動く: 虹彩があるはずの箱が、目を開けているときの長期の明るさの 1.3 倍より明るい、かつ 3 フレーム（遅いカメラでは 2 フレーム）続けて瞳が見えない
- ただし、最後に見えた瞳の小さい x 側（耳側）の縁が枠の左端から 16 px 以内で見えなくなり、まぶたの間がまだ虹彩の半径の 1.2 倍以上
  （5 フレームの中央値）開いているあいだは、閉じたにしない（端で保持）。目を外へ 25° 以上向けると、瞳が耳側の暗がりとつながって見つからず、
  枠の端で切られた虹彩の箱も開いた目の 1.31〜1.50 倍明るくなって、開いている目を閉じたと出していた（2026-10-09 15:23 は右を 35° 見て 9 秒）。
  保持しているあいだ、まぶた・細めは最後の開いた値（まぶたは 0.75 まで）、見開きは 0（瞳を見失うのは見開いて横を見たときが多く、
  18:17 は見開き 0.71 のまま 10 秒保持していた）。瞳がまた見えたらやめる。本当に閉じればまぶたが寄るので閉じたになる
  （閉じた目は 0.3〜0.8、外を向いて誤って閉じた目は 1.06〜1.59）。10/7〜10/9 の映像のリプレイで本物の閉じを落としたのは 10515 フレーム中 3
  （瞬きの最後のフレーム。瞬き自体は閉じたまま）。内（鼻の方）を向いて瞳がレンズ端の手前で見えなくなるときは、まぶたの間も閉じかけの目と
  同じくらい狭く、映像では本物の閉じと分けられないので、ここでは保持しない（frameeyeosc が Valve の視線で横を向いた目の「閉じた」を疑う）
- 閉じている間と、開いてから 80 ms は `eye_wide` と `eye_squint` は 0
- **校正なしで動く（既定）**。普段の目の開き（上まぶたの皮膚の線の高さと、まぶたの間の開き。どちらもピクセル）は、かぶってから
  「使えるフレーム」（瞳が見えていて、閉じていなくて、Valve の視線の上下がその人のいつもの角度（直近 1 分の中央値）から ±15° 以内）
  30 秒ぶんの **最頻値**（中央値ではない。見開き・よそ見・まばたきは裾にしかならない）。かぶってから約 35 秒で `baseline` が `ready` に
  なり、それまで `eye_wide` は 0（`eye_squint` も 0、`eye_lid` は開き具合では下がらない）
- そのあとも基準線はゆっくり追従する（同じ視線の条件）。HMD が少しずれても基準がずれたままにならない（15 秒の校正は 1 分もたたずに古くなっていた）
  - 皮膚の線: 使えるフレームではいつも、時定数 30 秒（1 時定数あたり見開きの一段の半分まで）。0.7.6 までは `eye_wide` < 0.2 のフレームだけ・60 秒で、
    低く覚えると（2026-10-09 19:42、目合わせ中に eyecam が立ち上がり直して右目を 17 px 低く）ずっと見開きと読んで動かなかった
    （右目の見開き 0.5 超え 69% → 25%、送るまぶたの中央値 0.91 → 0.75）。見開きを続けると、一段分なら約 22 秒は 0.5 以上で、そのあと基準に溶ける
    （1.4 段なら約 50 秒）。20 秒にすると 19:42 は 15% まで下がるが、手順の見開きが終わりに 0.3 まで落ちるものがあった
  - 開き: `eye_wide` と `eye_squint` がどちらも 0.6 未満のフレームで、時定数 20 秒。0.7.6 までは 0.2 未満だけで、上まぶたが 13〜14 px 下がって
    緩んだあと（16:37）細め 0.4〜0.5 と読まれ、基準が 2 分で 113 → 112 px しか動かず、まぶたが 0.55 / 0.53 のままだった（直したあと 0.72 / 0.73）。
    手順の細め（10/7 は 1.00 / 1.00、10/8 は 0.50 / 0.79）はそのまま。0.6 未満の細めを 20 秒より長く続けると、基準に溶ける
- 見開きの幅と閉じた開き（虹彩の半径の単位）は、**これまでに成功した `calib wear` の中央値**（履歴）× いまの虹彩の半径。履歴がまだないときは
  既定値（見開き 0.19、開き 0.88）を使い、`calib_saved` が false になる。虹彩の半径はかぶってから 10 秒は履歴の中央値を使う
- 視線が 0.3 秒以内に 8° 以上下がったら、0.3 秒 `eye_wide` = 0（下を見ると上まぶたが遅れてついてくるので、その間だけ皮膚の線が
  瞳から離れて見える。残っていた誤検出の主な原因）
- `eye_wide` は基準線から見開きの幅のある割合までを不感帯にして、そこから直線で 0→1（割合は見開きの感度で決まる。既定の 0.5 では
  32.5% から上がり始めて、60% で 0.5、87.5% で 1）。さらに、0.5 を
  100 ms（90 fps で 9 フレーム、15 fps で 2 フレーム）続けて超えるまでは 0.3 で頭打ちにし、一度出たら 0.3 を下回るまでそのまま出す（ヒステリシス）。上を見たときや
  皮膚の線の一瞬のゆれで見開きが出るのを防ぐため（以前は幅の 25% から 75% で 0→1、0.5 は幅の半分）
- 瞳もまぶたも見えないのに閉じてもいないとき（細めでまつげが瞳にかかったとき）は `eye_squint` = 1
- **`calib user` がまだのときは `eye_squint` は常に 0、`eye_lid` は目の開き具合では下がらない**（閉じたら 0、ふだん 0.75、見開きで
  1 まで上がるだけ）。視線の上下で開きが変わる分を補正できないうちは、開きだけで細めと判断しない（下を見たときの補正が取れなかった目も、
  細めが測れていれば `calib user` は通り、その目は標準の補正を使う。下の「校正」）
- 下を見ると、開いている目でも開きが狭くなる（上まぶたは瞳の 1.3 倍の速さで下がり、下まぶたは 0.7 倍）。`calib user` の曲線で
  その分を足し戻すが、いつもの視線の角度より 8° 以上下では、8° を超えた 1° ごとに虹彩の半径の 0.028 倍（30° 分まで）を**下限**、
  その 1.5 倍を上限にする。それより上（いつもの角度の近く）は補正しない。上を見たときは、曲線が「狭くなる」と言う分だけ足す
  （「広くなる」分は引かない）。校正の下を見る段では、左目の下まぶたが普段と同じだけ瞳の下に見つかることが多く（左目の 11 回中 6 回）、
  曲線が浅くなっていた（10/14: -37° で 0.18。録画で開いた目が狭くなるのは中央値 0.39）。10/14 の校正で流し直すと、手順の下を見る段の
  `eye_lid` は中央値 0.72 → 0.75、0.6 未満のフレーム 30% → 12%、細めの段は 0.32 のまま（0.6 未満 98% → 97%）
- 虹彩の箱がまぶたの皮膚くらい明るいときに見つかった「瞳」は、開いているときの瞳と暗さ・見えている割合・大きさ（0.45〜1.3 倍）が合わなければ
  捨てる（閉じたまぶたのしわやまつげの線を瞳と間違えて、閉眼が途切れるのを防ぐ）。明るい光でも箱はこのくらい明るくなるが、
  そのときの瞳は小さく（いつもの 0.55〜0.65 倍）なるだけで暗さも見え方も変わらない。しわは中が 24〜28 階調明るく、半分も見えず、
  大きさは 0.23〜0.42 倍。以前は大きさ ±30% で切っていて、bright の段の 26% が閉眼になっていた
- 瞳孔の大きさは、瞳が丸ごと見えているフレームだけで更新する: 64 本の光線の 75% 以上が縁に届き、形（b/a）がいつもの値から
  ±0.08 以内（まぶたがかかると楕円がつぶれる）、まばたきのあと 300 ms 以上たっている。それ以外のフレームは直前の値のまま
- 左右の瞳孔は一緒に動くので、同じ瞬間の左右の差から「いつもの左右差」（直近 60 秒の中央値。目ごとに虹彩の半径で割るので
  少しずれる。録画では L が 0.4〜1.2 mm 大きい）を引いて、1.5 mm を超えたら、自分の直近 10 秒からより外れている方の目を
  直前の値のまま・`confidence` 半分にする。serve のログに 30 秒ごと、食い違った回数・比べた回数・いつもの左右差が出る
- 校正セッション 5 本での食い違い（比べたペアのうち）: 前 0.0 / 0.2 / 0.8 / 3.6 / 2.4% → 後 0.0 / 0.9 / 0.2 / 0.0 / 0.0%
  （食い違いは、まばたきのあとや段の切り替わりなど、まぶたが瞳にかかる瞬間に集中していた）

### 目のプレビュー（パネル向け、`preview`）

パネルの「目のプレビュー」でカメラ映像を出すとき、目ごとの小さな映像と、ライブ処理がそのフレームで見つけたものを出す。
**頼まれているあいだだけ**（ctl.sock の `preview on` から 3 秒。パネルは 1 秒ごとに送り直す）、`--run-dir` の中の
`preview` に書く。ディスクには書かない。

- 頼まれていないあいだは何もしない（ファイルもない）。`preview off`、または送り直しが 3 秒止まると（パネルが落ちても、フレームが来ていなくても）、
  映像と見つけたものを 0 で上書きしてからファイルを消す。eyecam-rec が終わるときも同じ。kill -9 で残ったものは、次に起動したときに消す
- 場所は run フォルダ（既定 `/run/user/1000/eyecam/`、tmpfs）だけ。`--serve` は run フォルダが tmpfs でなければ `preview on` を断る。
  ファイルのモードは 0600（ディレクトリは 0700）
- 書くのはライブ処理のスレッドで、目ごとに毎秒約 15 枚（カメラの時刻で 1/15 秒の 0.9 倍たったフレーム。90 fps なら 6 枚に 1 枚）。
  400×400 のフレームを 2×2 の平均で 200×200 にして、その場で上書きする。Frame で 1 枚約 11〜13 µs（半分にして書くまで）、両目で 1 コアの約 0.04%。
  検出のしかたは変わらない（ライブ処理が見たフレームと、すでに求めた値を書くだけ）。ライブ処理がオフ（`live off`）や映像が止まっているあいだは書かない
- 映像の向き: ライブ処理が見る向き。上下は正しく（左目のカメラの上下逆さまのフレームは直してある）、**両目とも耳側が左（x の小さい側）**。
  左右は解剖学的な目（`eyes[0]` = 左目）。下の座標も同じ映像の上のもの
- 読み方: `O_RDONLY` で開いて `mmap(PROT_READ, MAP_SHARED)`。**書かないこと**。`seq` を読む（奇数なら書いている途中）→ 全体を写す →
  もう一度 `seq` を読み、変わっていたら読み直す（live と同じ seqlock）。`magic` / `version` / 大きさを確かめる。消えた・inode が変わったら開き直す
- 鮮度: 目ごとの `t_mono_ns` と `CLOCK_MONOTONIC` の差で（パネルは 0.5 秒より古ければ出さない）
- `~/.local/lib/eyecam/eyecam-rec --replay DIR --out x.csv --preview RUNDIR` で、録画を録画の速さで流しながら同じファイルを `RUNDIR/preview` に書ける（開発用。ライブと同じく
  tmpfs のフォルダだけ。/dev/shm/… など。終わると消す）。パネルの `--fake-preview --preview-sheet --eyecam-dir RUNDIR --dump-png …` で、その映像で描ける

ファイル（リトルエンディアン、81920 バイト = 20 ページ。使うのは先頭の 64 + 2 × 40064 バイトと、そのあとのまぶたの線 2 × 64 バイト）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u32 | `magic` | `0x56505945`（"EYPV"） |
| 4 | u32 | `version` | 1。並びや意味を変えたら上げる |
| 8 | u32 | `header_size` | 64 |
| 12 | u32 | `eye_size` | 1 目ぶんの大きさ（64 + 幅 × 高さ = 40064） |
| 16 | u32 | `width` | 200 |
| 20 | u32 | `height` | 200 |
| 24 | u32 | `seq` | seqlock。書いている間は奇数 |
| 28 | u32 | `writer_pid` | eyecam-rec のプロセス ID |
| 32 | u64 | `writer_start_ns` | ファイルを作った時刻（`CLOCK_MONOTONIC` の ns） |
| 40 | u64 | `t_mono_ns` | 最後に書いた映像の撮影時刻 |
| 48 | u32 | `on` | 1 = 映像を出している、0 = 止めた（映像を 0 で上書きしてファイルを消す前に 0 にする） |
| 52 | u32 | `lids_at` | まぶたの線の場所（64 + 2 × 40064 = 80192）。0 ならない（この欄ができる前の eyecam-rec） |
| 56 | u32 | `lid_size` | 1 目ぶんのまぶたの線の大きさ（64） |
| 60 | — | （予約） | 0 |
| 64 | eye[2] | `eyes` | 左目（64）、右目（64 + 40064）。下の表 |
| `lids_at` | lids[2] | `lids` | 左目、右目（`lids_at` + `lid_size`）のまぶたの線。下の 2 つ目の表 |

まぶたの線は version 1 で使っていなかった最後のページの残りに足したので、`version` は 1 のまま（知らない読み手は今までどおり読める）。
読み手は `lids_at` が 0 でなく、絵のあとにあって、ファイルに収まるときだけ読む。

各目（オフセットは目の先頭から）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | u64 | `t_mono_ns` | この映像のフレームの撮影時刻（`CLOCK_MONOTONIC` ns）。0 ならまだ映像がない |
| 8 | u64 | `count` | この目で書いた映像の数 |
| 16 | u32 | `flags` | ビットの和: 1 瞳が見つかった / 2 閉じていると読んだ（live の `closed`） |
| 20 | f32 | `pupil_x` | 見つけた瞳の中心 x（映像の px、0〜200）。見つからなければ NaN |
| 24 | f32 | `pupil_y` | 同 y |
| 28 | f32 | `pupil_r` | 瞳の半径（映像の px。楕円の長いほうの半径） |
| 32 | f32 | `window_left` | 瞳を探す枠の左（耳側）の半分。広げた探索の左端 `search_x_min`（広げていなければ、かぶりごとに決まる `x_min`） |
| 36 | f32 | `window_top` | 同 上（35 = 元の 70 行） |
| 40 | f32 | `window_right` | 同 右（レンズ端の半分） |
| 44 | f32 | `window_bottom` | 同 下（160 = 元の 320 行） |
| 48 | — | （予約） | 0 |
| 64 | u8[200×200] | `pixels` | 8 bit の灰色、上の行から。2×2 の平均（四捨五入） |

各目のまぶたの線（オフセットは `lids_at` + 目 × `lid_size` から。同じフレームでライブ処理が値を測った線。座標は映像の px）:

| オフセット | 型 | 名前 | 中身 |
|---|---|---|---|
| 0 | f32 | `eye_lid` | そのフレームで送った EyeLid（live の `eye_lid`）。値が有効でなければ NaN |
| 4 | f32 | `upper_x0` | 上まぶたの皮膚の線（`upper_skin_y` の線）を当てはめた最初の列 |
| 8 | f32 | `upper_x1` | 同 最後の列 |
| 12 | f32 | `upper_y0` | 同 `upper_x0` での行。線はこの 3 つの行を通る放物線 |
| 16 | f32 | `upper_ym` | 同 `upper_x0` と `upper_x1` のまん中での行 |
| 20 | f32 | `upper_y1` | 同 `upper_x1` での行 |
| 24 | f32 | `upper_margin` | まぶたのふち（開きを測る線、`upper_y`）が皮膚の線より下にある分 |
| 28 | f32 | `lower_x0` | 下まぶたの線（`lower_y` の線）。並びは上まぶたと同じ（28 最初の列 〜 44 最後の列での行） |
| 48 | — | （予約） | 0 |

線がないフレーム（見つからない、帯の端に押しつけられた `upper_edge` / `lower_edge`、下の線を前の線で置き換えた
`LOWER_DROP_MAX`）は、その線の 5 つと `upper_margin` が NaN。瞳が見えないフレームでも、最後の瞳の場所で測った線があれば書く。
線は検出の中で当てはめた放物線をそのまま半分にしただけで、検出のしかたは変わらない（録画を `--replay` で流した CSV がこの欄の前と
バイト単位で同じ）

### 保存してるデータ（パネル向け、`stored` と `delete`）

`--serve` のあいだ、データのフォルダ（`--out`、ふつうは `~/eyecam`）のうち大きくなるものを、自分のスレッドで（nice 15）10 秒ごとに数えて
status.json の `stored` に出す。パネルの詳細タブの「データ」が、それを見て ctl.sock の `delete rec` / `delete calib_images` を送る。
何を書いているかを知っている eyecam-rec が消すので、録画中・校正中は断り、消しているあいだは新しい録画や校正を始めない
（`deleting` を status の鍵の中で立て、`start` / `calib` も同じ鍵の中で見る）。

- `rec`: 目の撮影の録画 `rec_YYYY-MM-DD_HH-MM-SS/`（1 回で約 2.5 GB）。フォルダごと消す
- `calib_images`: `dev` が settings.json でオンのときに校正が残す目の画像。`calib_YYYY-MM-DD_HH-MM-SS/` の `eye_L.raw`・`eye_R.raw`・
  `headers.bin`・`lock_dump.bin` だけを消す（1 回で約 560 MB）。フォルダと、ほかのファイルは残す: `calib_result.json` は、calib.json に
  見開きの履歴が無いときにそこから作り直す元（`live::CalibFile::history_from_results`）で、起動し直したあとの `last_calib` の元
  （`status::LastCalib::newest_in`）で、パネルの記録と細めの学習用の録画が写しを取る元。`meta.txt`・`frames.csv`・`valve.csv`・
  `cues.csv`・`calib_samples.csv` も小さい文字のファイルなので残す
- 名前がこの形の、本物のフォルダだけ（リンクはたどらないし、リンク自体も消さない）。直下だけを見るので、細めの学習用の録画
  （`contrib/`。パネルに、先に送ってから消すよう書いた自分の［録画を消す］がある）とドリフトの記録（`drift/`。数字だけで数 MB）は数えず、消さない
- 消せないファイルがあっても残りは消し、最初のひとつのパスと理由を `stored.deleted.error` に出す

### ドリフトの記録（調査用、`driftlog`）

「長くかぶっているとまぶたがずれてくる」を調べるための記録。かぶりの最初に決めて動かさない値（瞳を探す枠の左端 `x_min` は
かぶってから約 20 秒で決まる、閉じの判定が比べる開いた目の箱の明るさ）と、ゆっくり追従する値（基準線）を、瞳の位置や
Valve の値と並べて 1 秒ごとに残す。ライブ処理がもう計算している値を読むだけで、目の値の計算は何も変わらない（録画を
`--replay` で流した CSV が、この機能の前とバイト単位で同じ）。

```sh
echo 'driftlog on' | socat - UNIX-CONNECT:/run/user/1000/eyecam/ctl.sock    # ok /home/steamos/eyecam/drift/drift_….csv
# … 長くかぶる …
echo 'driftlog off' | socat - UNIX-CONNECT:/run/user/1000/eyecam/ctl.sock
python3 ~/eyecam-src/tools/drift_report.py ~/eyecam/drift/drift_….csv      # 5 分ごとのまとめと、ずれた値の印
```

- 場所: `~/eyecam/drift/drift_YYYY-MM-DD_HH-MM-SS.csv`（`--out` の下の `drift/`。なければ作る。`on` のたびに新しいファイル。同じ秒に 2 回なら `_2`）
- パネル: 目のカメラを使っているとき、パネルの「目のログ」（`frameeyeosc --record`）を記録している間は、パネルが
  `driftlog on eyes_YYYY-MM-DD_HH-MM-SS`（目のログと同じ名前）を送り、`~/eyecam/drift/eyes_YYYY-MM-DD_HH-MM-SS.eyecam.csv`
  に書く（その名前がもうあれば `eyes_…_2.eyecam.csv`）。どのファイルかは目のログの `.log` に `[panel] eyecam drift log: …` と残る。
  記録が終わると（止めた・失敗した・60 分たった・パネルが終わった）`driftlog off`。パネルが落ちて `eyes_*.eyecam.csv` が
  書かれたままなら、次にパネルが起きたとき、目のログを記録していなければ `driftlog off` を送る。手で始めた
  `drift_*.csv` には、パネルは `on` も `off` も送らない。`driftlog` のない古い eyecam-rec には何も送らない
- 書くのはライブ処理のスレッドで、フレームが来ている間だけ（かぶっていない間、`live off` の間は行が増えない）。バッファを通して書き、
  `driftlog off` か eyecam-rec の終了（`systemctl --user stop eyecam` など）で残りを書いてファイルを閉じる。kill -9 では最後の 20 秒ほどが残らない
- 大きさ: 両目で 1 秒に約 350 バイト（1 時間で約 1.3 MB）。1 ファイル 50 MB で書くのをやめる（status.json の `driftlog.full`）
- 映像は書かない。数字だけ。ヘッドセットの中だけに残り、どこにも送らない。自動では消さないので、要らなくなったら消してね
  （`rm -r ~/eyecam/drift`）

1 行 = 1 つの目の、カメラの時計で 1 秒ぶんのフレーム（かぶり直しと、記録の終わりでは短くなる）。割合はそのフレームの中での割合、
位置と大きさはフレームの中央値、基準になる値はその秒の最後のフレームのとき。値がないところは空。目は解剖学的な左右（`live` と同じ）。

| 列 | 中身 |
|---|---|
| `wall_unix` | 行を書いた時刻（UNIX 秒、壁時計）。`--replay` では空 |
| `t_raw` | その秒の最後のフレームの時刻（CLOCK_MONOTONIC_RAW の秒。録画の `t_cam`・Valve の `sample_time` と同じ時計） |
| `eye` | `L` / `R` |
| `wear` | この記録の中で何回目のかぶりか（0 から。映像が 10 秒止まってライブ処理がかぶり直しと判断するたびに 1 増える） |
| `wear_s` | このかぶりの最初のフレームからの秒（ライブ処理の数え方） |
| `frames` | その秒のフレーム数 |
| `x_min`, `x_max` | 瞳を探す枠の左端（耳側）と右端（レンズ端）、px |
| `y_min`, `y_max` | 瞳を探す枠の上と下（行。いまは 70 と 320 で固定） |
| `x_min_src` | `x_min` の出どころ: `shade`（耳側の暗い部分が終わる所 − 10 px）/ `fixed`（暗い部分が 196 列より内まで来ているので試作の 186 のまま）/ `floor`（下限の 100） |
| `x_min_set_s` | `x_min` と `x_max` を最後に計算し直したときの `wear_s`（かぶってから 20 秒まで 0.5 秒ごと。そのあとは動かない） |
| `x_min_frames` | `x_min` と `x_max` を出した列の平均に入ったフレーム数（最大 40） |
| `search_x_min` | 広げた探索の左端（その秒の最後のフレームのあと）。`x_min` と同じなら広げていない。`x_min` − 24 まで（上の「ライブ処理」。calib_result.json の `diag` の `search_x_min` は `x_min` のほう） |
| `pupil_share` | 瞳が見つかったフレームの割合 |
| `pupil_cx`, `pupil_cy`, `pupil_r` | 見つかった瞳の中心と半径（楕円の長い方の半径）の中央値、px（上下を直した 400×400 の映像） |
| `iris_r` | 使っている虹彩の半径 R、px |
| `edge_held_share` | 枠の左端で瞳を見失って、閉じたにせず開いたままにしたフレームの割合（`edge_held`） |
| `closed_share` | 閉じたと出したフレームの割合 |
| `box_f` | 虹彩の箱の明るさ（5 フレームの中央値）の中央値 |
| `box_open`, `box_open_n` | 閉じの判定が比べる、開いた目の箱の明るさ（直近 60 秒の中央値）と、そのサンプル数（30 以上で使う） |
| `box_ratio`, `box_ratio_max` | `box_f / box_open` の中央値と最大（1.3 を超えて瞳が 3 フレーム見えないと閉じた） |
| `skin_px`, `ap_px` | 皮膚の線（瞳の中心から上まぶたの皮膚の線まで）とまぶたの間の開き、px（5 フレームの中央値の中央値） |
| `base_skin_px`, `base_ap_px` | 自動の基準線: 皮膚の線と開き（`ap_n`）、px。覚えている途中はその時点の最頻値 |
| `widen_step_px` | 見開きの幅（履歴の中央値 × いまの R）、px |
| `ready` | 基準線ができている（1）か、覚えている途中（0） |
| `lid`, `wide`, `squint` | 出した `eye_lid`・`eye_wide`・`eye_squint` の中央値 |
| `valve_open`, `valve_pitch` | Valve のその目の開き具合と視線の上下（度）の中央値 |

`tools/drift_report.py`（python3、標準ライブラリだけ）は、目ごと・かぶりごとに、`wear_s` で 5 分（`--bucket 秒` で変更）ずつ区切って、
瞳が見つかった割合・瞳の位置・瞳の耳側の縁と `x_min` の差・`x_min`・`box_open`・Valve が 0.6 以上のときに閉じたと出した割合・
枠の端で保持した割合・`ap_n`・皮膚の線を出し、最初と最後の区切りを比べて、瞳が 8 px 以上動いた・見つかる割合が 15 ポイント以上
下がった・Valve が開いているのに閉じたと出す割合が 5 ポイント以上増えた・`box_open` や `ap_n` が 10% 以上変わった・瞳の耳側の縁が
`x_min` から 16 px 未満、に印を付ける（半分に満たない区切りは比べない）。

### settings.json

`~/.config/eyecam/settings.json`。なければ既定値。知らないキーは無視し、範囲外・型ちがいの値は既定値になる。

```json
{
  "version": 1,
  "widen_sensitivity": 0.5,
  "dev": false,
  "lid_veto": false
}
```

- `widen_sensitivity`: 見開きの感度 0〜1（パネルの `set widen_sensitivity` が書く。下の「見開きの感度」）。書くときは `dev` と `lid_veto` はそのまま残す
- `dev`: 開発者モード（既定 false）。**手で書き換える**（ctl のコマンドはない）。true のときだけ、校正（`calib wear` / `calib user`）でも
  録画と同じく目の映像（`eye_L.raw`, `eye_R.raw`, `headers.bin`, `lock_dump.bin`）を残す。status.json の `dev` に出る。
  起動中に書き換えても、status.json には次の書き直しで、校正には次の校正から効く
- `lid_veto`: まぶたの拒否権（既定 false。下の「まぶたの拒否権」）。パネルの `set lid_veto on|off` が書く（手で書き換えてもよい）。
  書くときは `widen_sensitivity` と `dev` はそのまま残す。true で拒否権が入り、false（と true 以外の値）では古典の値だけになる。起動中に書き換えても、0.1 秒ほどで次のフレームから効く。status.json の `lid_veto.on` に出る
- `small_pupil`: 明るいところで小さくなった瞳を、少し見失っただけで閉じたと読まない扱い（既定 true。下の「録画を通して確かめる」の `--no-small-pupil`）。**手で書き換える**（ctl のコマンドもパネルもない）。false（だけ）で前の規則になる。起動中に書き換えても、次のフレームから効く。既定のままならファイルに書かれない
- `glints`: グリント（瞳のそばのアイトラッキングの LED の映り込み）を追ってヘッドセットのずれを出すこと（共有メモリのグリントの部分のずれ）と、
  録画の `glints.csv`（**開発用**。既定 false）。**手で書き換える**。frameeyeosc の gaze_source "pupil"・pupil_slip_correction / gaze_guard の試験と開発者の確かめにしか
  使わないので、ふだんは追わない（瞳のあるフレームごとに約 20〜90 µs）。false でも、グリントの部分には各フレームの瞳の中心を書く（frameeyeosc の
  眼球の視線が読む）。ずれ・型・グリントの数は 0。`glint template` を受けると、eyecam-rec が止まるまで、ここが false でも追う（`glints on <秒>` なら、その秒数のあいだだけ）。起動中に書き換えても
  次のフレームから効く。status.json の `glints` に出る（`glint template` で入ったときも true）。true のときだけファイルに書かれる
- `lower_lid`: 下まぶたの持ち上がりの試作（**試験中**。既定 false）。**手で書き換える**（ctl のコマンドはない）。true のときだけライブで計算して
  （1 フレームあたり少し重くなる）、共有メモリの `lower_lid` に出す。false なら計算もせず NaN。起動中に書き換えても、0.1 秒ほどで次のフレームから効く。
  status.json の `lower_lid` に出る。パネルの `set ...` が書くときもそのまま残す。true のときだけファイルに書かれる
- `wide_line`: 見開きの縁（**試験中**。既定 false。下の「見開きの縁」）。**手で書き換える**（ctl のコマンドはない）。true のときだけ、上まぶたを
  上げたときの縁を探して皮膚の線に使う。起動中に書き換えても、0.1 秒ほどで次のフレームから効く。status.json の `wide_line` に出る。
  パネルの `set ...` が書くときもそのまま残す。true のときだけファイルに書かれる。false なら出力は入れる前とバイト単位で同じ
- `source`: 目のカメラのバッファをどこからもらうか（**試験中**。既定 `auto`。パネルの「映像のもらい方」カードの `set source` が書く。手で書き換えてもよい。`--source` があればそちらが勝つ）。
  `set source` はすぐに効く（上の ctl.sock の表）。手で書き換えたときは起動したときに読む（書き換えたら eyecam.service を再起動）。既定のままならファイルに書かれない
  - `grab`: eyecam-grab（今までどおり）
  - `dsp`: Valve の dsp_service（root で動いている）から、eyecam-grab なしでもらう。抽象 unix ソケット `dsp_service` につなぐと、
    サービスが先に "ADSP" と 2 つの udmabuf の記述子（16 MiB と 32 MiB）を送ってくる。16 MiB のほう（目のカメラのリングがある）
    だけを読み取り専用で mmap し、32 MiB のほうはすぐ閉じる。返事は要求の種類 0（通知は要らない）だけで、バッファには何も書かない。
    相手が root の `dsp_service` であること・中身が 16 MiB の udmabuf であることを確かめる。つないだままにしておき、切れたら
    バッファを手放して、つなぎ直す（つながらない間は 1・2・4・8・16・30 秒おき）
  - `auto`（既定。0.8.2 までの既定は `grab`）: `--serve` では、インストール済みの eyecam-grab が使えるならそれ、なければ（または自動の grab が 2 回続けて失敗したら）dsp。
    dsp_service が続けて 5 回（15 秒ほど）つながらなかったら、status.json の `auto_grab` を `dsp_unreachable` にしてパネルに道具の手順を出させる。
    そのあいだも dsp_service につなぎ直し、道具が入って使えるようになったら（1 秒おきに見る）eyecam-grab に切り替える。
    dsp を使っている間に eyecam-grab を入れても、切り替わるのは次にバッファをもらい直すとき（dsp_service が切れたとき、`set source auto` を送ったときなど）。
    録画（`--serve` なし）では自動の grab が走らないので、いつも dsp
  - 起動の順番（2026-10-31 に Frame で確認）: 起動直後は、eyecam が Valve の目のサーバーより先に（起動から 8 秒で）dsp_service の
    バッファをもらったが、そのあと Valve の視線トラッキングはふつうに動いた（Valve のクライアント 5 つと eyecam）。SteamVR を
    再起動しても eyecam の接続とバッファはそのままで、vrserver が戻って 3 秒ほどで目の映像をまた見つけた。動いている間につないだ
    ときも、Valve 側の接続は切れなかった
- `eyecam-rec --dsp-selftest 5`: dsp_service につないでバッファを読み取り専用で mmap し、5 秒間スロットの見出しを見て
  （新しいフレームの数・見えたときの古さ）、リングを一度探して、表示して終わる。ソケットも status.json も作らないので、
  動いている eyecam.service の横で走らせてよい

### 校正

| コマンド | 段（ビープも録画と同じ） | 長さ | わかること |
|---|---|---|---|
| `calib wear`（**しなくてもよい**。最初に一度だけはしてほしい） | lead_in 3 → close 2 → normal 5 → widen 3 → normal 2 → widen 3 | 18 秒 | 普段の開き（基準線の出発点にする。そのあとは追従する）・見開きの幅と閉じた開き（履歴に足す）・虹彩の半径 |
| `calib user`（一度だけ） | lead_in 3 → squint 5 → look_up 5 → look_down 5 | 18 秒 | 視線の上下と目の開きの関係（2 次式、測った範囲で頭打ち。下を見たときは決まった下限と上限の間で使う）・細めの深さ |

- 各段の最初の 0.8 秒（反応の遅れ）は使わない
- **要るフレーム数は、カメラがその段に届けた枚数に合わせる**: その目の「段のフレームの X %」「カメラの速さで Y 秒ぶん」「Z 枚」の
  いちばん大きいもの（速さは校正のフレームの時刻から）。90 fps ではどれも今までと同じ数になり、毎秒 15 枚のカメラでも通る
  （#23: 普段の段が 81 枚しかなく「90 必要」で必ず失敗していた）:

  | 何が | X | Y | Z | 90 fps | 15 fps |
  |---|---|---|---|---|---|
  | 普段の段で瞳（と上まぶたの線） | 18 % | 1 秒 | 12 | 90 / 486 | 15 / 81 |
  | 見開きの段で瞳（見開きを測る） | 14 % | 0.67 秒 | 8 | 60 / 396 | 10 / 66 |
  | 閉じの段で開き | 15 % | 0.22 秒 | 3 | 20 / 108 | 3 / 18 |
  | `calib user` の視線と開きの点 | 15 % | 1.67 秒 | 25 | 150 / 954 | 25 / 159 |
  | `calib user` の細め・下を見る段 | 7 % | 0.33 秒 | 5 | 30 / 378 | 5 / 63 |
  | 瞳孔の範囲（bright・dark） | 8 % | 0.67 秒 | 8 | 60 | 10 |

  メッセージの「N 必要」はその目の本当の数（左右で違えば目ごとの文）。カメラが毎秒 60 枚より少ないときに失敗したら、最後に
  「。カメラの映像が毎秒 15 枚しか届いていない」が付く（英語 ". The eye cameras deliver only 15 frames a second"）。
  calib_result.json の `thresholds` に目ごと `[左, 右]` の `fps` と要った数（`normal_frames_min` など）、決め方（`rule`）が入る
- `calib user` は、同じかぶりで `calib wear` が済んでいないと断る。視線は Valve の値を使うので、frameeyeosc が動いている必要がある
- **`calib wear` で閉じる・普段は取れたのに見開きが取れなかったとき（見開きのフレームが足りない、幅が 0.05 未満か 1.1 より大きい）は、失敗にしない**。
  1.1 より大きい幅は、普段と見開きで別の線を取ったものとみる（開発者の 47 回で 0.15〜0.43。度付きインサートの人の 0.8.2-beta.1 で 1.165 / 1.054、
  その人の 2026-10-23 の録画では普段がまぶたの縁、見開きがまつ毛の先だった。同じ人の 2026-10-17 の校正で普段の範囲から測った 0.83〜0.87 は通す）。
  普段の開き・閉じた開きはこの校正の値を使い、見開きの幅は履歴の中央値（0.9 より大きい幅は除く。なければ既定の 0.19）。この回の幅は履歴に入れない。
  `message` は「校正できた（見開きは取れなかったので、いつもの幅を使うよ）」、`last_calib_widen` は `default`、`calib_state` の 1 は立つ
- **`calib wear` で片目だけ失敗したとき（瞳が見えない・上まぶたの線が取れない・閉じが検出できない）も、失敗にしない**。
  通った目はこの校正の値、失敗した目は前の `calib wear` の値（calib.json の `wear`。なければもう片目の値〔虹彩の半径の単位〕に、
  その目の履歴の中央値〔なければ既定〕の見開きの幅・閉じた開きと虹彩の半径を合わせた仮の値）を使う。`setup_done` は立ち、
  この回の値は履歴に入れない。`message` は「校正できた（右目は瞳がうまく見えなかったので、前の値を使うよ）[12/486、90 必要]」
  （前の値がないとき、または前の値もその目が失敗したときのもの〔calib.json の `wear.failed_eye` が同じ目〕のときは、この校正のもう片目から
  仮の値を作って「仮の値を使うよ」。見開きも取れなかったら「。見開きは取れなかったので、いつもの幅を使うよ」が続く）、
  status.json の `calib_failed_eye` が `L` / `R`
- **`calib user` で細めは測れたのに、下を見たときの補正（視線と開きの曲線）が取れなかった目があっても、失敗にしない**。
  取れないのは: 下を見たときの開きが普段の 0.95 倍より大きい、下を見たら下まぶたが上に動いた、下を見る段で使えるフレームが足りない
  （「左目: 下を見ているあいだ瞳が見えなかった（もう一度、下を見てね）[0/378、30 必要]」）、
  普段・上・下を見る段で、瞳は見えたのにまぶたの線が取れたフレームが足りない（「150 必要」）。
  まつげが長いと、まぶたの線がまつげに乗って
  下を見ても開きがほとんど変わらず、ここで必ず落ちていた（そのあいだは `eye_squint` がずっと 0 だった）。
  下を見たときの開きと下まぶたは、**その段の中で（ラベルの付いた最初のフレーム、段の始まりから 0.8 秒のところから）瞳が見えた位置で測ったフレームだけ**から出す。
  瞳のないフレームのまぶたは最後に瞳が見えた位置で測るので、上を見たときに瞳が見えて、下を見る途中で一度も見えないと、上を見た位置で
  測った線になる（#54: 左目の下まぶたが 241.6 px／普段 249.9 px で「上に動いた」になり、下を見る段の 67% が閉じた判定だった）。
  calib_result.json の `values` の `look_down_frames` は使ったフレーム、`look_down_frames_stale` は外したフレームの数。
  その目は**細めの深さ `f_sq` はこの校正の値**、下を見たときの補正は、前のユーザー校正（calib.json の `user`）にその目の測れた補正
  （`pitch_c` / `pitch_lo` / `pitch_hi` が下の標準の値でない）があれば**前の値のまま**（かぶりの校正で片目が前の値を使うのと同じ）、
  なければ**標準の値**（ユーザー校正がないときと同じ: `pitch_c` が `[0, 0, 0]`、
  `pitch_lo` / `pitch_hi` が -90 / 90。いつもの角度より 8° 以上下で、決まった下限〔1° ごとに虹彩の半径の 0.028 倍〕だけ足し戻す）にして保存する。
  もう片目はふだんどおり。`message` は「校正できた（右目は下を見たときの補正を標準の値にしたよ）」／「校正できた（右目は下を見たときの補正を
  前の値のままにしたよ）」（両目が同じなら「両目とも…」、違えば「校正できた（左目は…前の値のままにしたよ。右目は…標準の値にしたよ）」。英語
  「Calibrated (Right eye: using the standard correction for looking down)」／「Calibrated (Right eye: keeping the previous correction
  for looking down)」）、`state` は `idle`、`calib_state` の 2 は立つ。
  左右の差の警告は、このときは細めだけ比べる（「…にしたよ）。注意: 左右の差が大きい [細め 0.27]」）。calib_result.json の
  `look_down_default` が `[左, 右]` で、標準の値にした目を、`look_down_previous` が前の値のままにした目を言う。**細めが取れなかった目（細めのフレームが足りない、浅い）や瞳が見えない目が
  あれば、今までどおり失敗**（もう片目の下を見る段が通っていても。`message` も今までと同じ）。片目だけの細めは保存しない
  （アバターの片目だけが細まるのを避けるため。細めはやり直せば取れることが多い）
- **`calib user` で細めが閉じたときより狭すぎた目（`f_sq` が -0.5 未満）があっても、失敗にしない**。強く細めると閉じた判定になり
  （#54: 細めの段の 91〜100% が閉じた判定、Valve の開きは 0.02〜0.26）、下まぶたが押し上がって、力を抜いて閉じた目より線が近く測れる
  （右目の線の間が細めで 14 px、閉じたときは 43 px。`f_sq` は流し直しで -0.63、本番の 3 回で -2.66・-3.12）。やり直しても同じになりやすい。
  その目の細めは前のユーザー校正の値（その目の `f_sq` / `sq_depth`。`sq_depth` があるとき＝測れた細めのときだけ）、なければ
  標準の値（`f_sq` 0.31、`sq_depth` なし）にし、
  下を見たときの補正はこの校正の値（取れなければ上のとおり）で保存する。もう片目はふだんどおり。`message` は
  「校正できた（右目は細めが強すぎて閉じた目と区別できなかったので、細めは標準の値にしたよ）」／「…細めは前の値を使うよ」（両目が同じなら
  「両目とも…」。下を見たときの補正の文が続くときは「。」でつなぐ。英語「Calibrated (Right eye: squinted too hard to tell from a closed eye,
  using the standard squint)」／「…, keeping the previous squint)」）。左右の差の警告は、細めを測れた目どうしでだけ細めを比べる
  （「注意: 左右の差が大きい [下を見たとき 0.30]」）。calib_result.json の `squint_default` / `squint_previous`（`[左, 右]`）と
  status.json の `user_squint_default` / `user_squint_previous` がその目を言う
- やり直しになる場合（`state` が `error` になり、`message` に理由）: `calib wear` は両目とも失敗したとき、`calib user` は
  どちらかの目で次のどれかが起きたとき: 瞳が見えない、細めが測れない・浅い（閉じ〜普段の 85% 以上）、Valve の視線がない
  （細めが閉じたときより狭すぎる目〔`f_sq` が -0.5 未満〕は、上のとおり失敗にしない。ほかの目の理由で失敗するときは、その目の
  「右目の細めが閉じたときより狭かった（もう一度、目を閉じずに細めてね）[f_sq -0.78]」〔英語「Right eye: the squint was narrower than the
  closed eye (try again without closing it) [f_sq -0.78]」〕も並ぶ。そのまま使うと細めは、目が閉じたと読まれるまでに 1 / (1 − f_sq) = 0.67
  までしか上がらない。通ったユーザー校正 19 回の `f_sq` は -0.25〜0.71 で、0 未満は 2 回〔-0.25・-0.22。かぶりの校正の閉じた開きが少し高い〕。
  -0.5 未満は失敗した回と録画の流し直しの -0.78・-0.88・-1.47、#54 の -0.63・-2.66・-3.12 だけ）
  （下を見たときの補正だけが取れなかった目は、上のとおり失敗にしない。ほかの目の理由で失敗するときは、`message` にその目の理由も今までどおり並ぶ）。
  **両目を調べてから言う**: 両目とも同じ理由なら「両目の…」、違えば目ごとの文を「。」でつなぐ。例:
  - 「両目の瞳がうまく見えなかった（HMD のかぶり方を直して、もう一度）[左 12/486・右 30/486、90 必要]」（普段の段のフレームのうち瞳が見えた数）
  - 「左目の上まぶたの線が見つからなかった（HMD のかぶり方を直して、もう一度）[40/486、90 必要]」（瞳は見えたのに、上まぶたの皮膚の線が取れなかった）
  - 「左目の瞳がうまく見えなかった（…）[12/486、90 必要]。右目を閉じたのが検出できなかった（もう一度、しっかり閉じてね）」
  - 「両目の細めが浅かった（もう一度、しっかり細めてね）[左 f_sq 0.91・右 f_sq 0.88]」
  - カメラが毎秒 15 枚のとき: 「両目の瞳がうまく見えなかった（…）[左 5/81・右 3/81、15 必要]。カメラの映像が毎秒 15 枚しか届いていない」
  - `calib user` で瞳が見えないときは「左目の瞳がうまく見えなかった（…）[100/600、150 必要]」（Valve の視線がないときだけ「視線の向き（Valve）が取れなかった…」）
  英語（`message_en`）は「Both eyes: couldn't see the pupil well (adjust the headset and try again) [L 12/486, R 30/486, 90 needed]」のようになる
- 左右の変化の差（下を見たとき・細めたとき）が虹彩の半径の 0.2 倍以上なら **警告だけ**（やり直しにはしない）。
  `message` に「校正できた（ユーザー）。注意: 左右の差が大きい [下を見たとき 0.39、細め 0.08]」のように出て、calib.json の
  `user.warnings` に残る（問題のない録画でも 4 本中 2 本でこうなったため）
- 瞳孔の範囲は校正の段に入れていない。bright と dark の段がある録画（`start widen` など）を最後まで録ると、その間の瞳孔から
  （明るいときの 5 パーセンタイル〜暗いときの 95 パーセンタイル）保存する
- **校正のたびに（失敗しても、止めても）`~/eyecam/calib_YYYY-MM-DD_HH-MM-SS/` に保存する。ただし目の映像は残さない**:
  ふだんは小さなテキストだけ（`calib_result.json`, `calib_samples.csv`, `cues.csv`, `frames.csv`, `valve.csv`, `meta.txt`。合わせて 1 MB ほど）で、
  `eye_L.raw`, `eye_R.raw`, `headers.bin`, `lock_dump.bin` は最初から書かない（meta.txt に `images=none …`）。
  settings.json で `"dev": true` のときだけ、録画と同じ形式で映像も残す（約 0.5 GB / 回、meta.txt に `images=kept`）。
  中身は `calib_result.json`（`ok`・`failed_eye`〔wear のときの `calib_failed_eye`。途中で止めたら `""`。user ではいつも `""`〕・
  user のときだけ `look_down_default`〔`[左, 右]` の bool。下を見たときの補正を標準の値にして通した目。失敗・途中で止めたら `[false, false]`〕と
  `look_down_previous`〔同じ形。下を見たときの補正を前のユーザー校正の値のままにして通した目〕と `squint_default` / `squint_previous`
  〔同じ形。細めを標準の値／前の値にして通した目〕・`message`・目ごとの中間値: 虹彩の半径、普段/見開きの skin_up と見開きの幅、普段/閉じの開き、
  普段の段で瞳が見えたフレーム数 `normal_frames_with_pupil` とそのうち上まぶたの線も取れた数 `normal_frames_with_lid_line`、
  user なら細めの深さや下を見たときの開きの比、それぞれのしきい値・できた校正の値）と
  `calib_samples.csv`（当てはめに使った各フレーム: 目・時刻・段・瞳の有無・skin_up・開き・瞳孔・視線・下まぶた・R、
  瞳の中心・瞳がなかった理由・探した枠のコントラスト・枠の左端・目安を忘れたか、そのフレームの上まぶたの線の inlier の割合 `upper_frac`、
  線が探す範囲の端に張り付いて「線なし」にしたか `lid_edge`、見開き用の高い範囲で探した線 `skin_up2` とその `upper_frac2`〔普段・見開きの段の
  瞳があるフレームだけ。ほかは空〕）。
  見開きの段で、瞳が見えたフレームの半分以上に普段の線の近く（普段より虹彩の半径の 0.2 倍下まで）の線がないときは、まぶたが探す範囲の
  上に出たとみて、高い範囲（瞳の中心から虹彩の半径の 1.6〜3.2 倍上）の線から見開きを測る（inlier 0.75 以上、普段から 1.5 倍以内、
  前後のフレームと 0.1 以内、普段の段にも同じ高さで出る線〔しわ・眉〕は除く）。足りなければ今までどおり。
  高い範囲が普段の段のフレームの 1/4 以上でも線を見つけていて（inlier 0.5 以上）、見開きの線がその中央値より上なら、同じ線が見開きで
  上がったとみて（度付きインサートの人の長いまつ毛の先: 普段 1.69 → 見開き 2.01）、見開きの幅はその上がった分にする（`widen_upper_rose_from` にその中央値）。目ごとの `widen_source`
  （`main` / `upper` / `fallback`）と数（`widen_frames_no_line_near_normal`・`widen_frames_upper_good`・`widen_frames_upper_used`・
  `widen_upper_fixed_line`・`widen_upper_rose_from`）が calib_result.json に入る。
  普段の範囲の線で測るとき（`main` / `fallback`）、見開きの高さは見開きの段ごとの中央値のうち一番低いもの（線の取れたフレームが 30 以上の段だけ。
  どの段も足りなければ全部の中央値）。どこかの段で線が高く読まれても、ライブでは毎回届く幅にするため（度付きインサートの人の左目: 1 回目 1.81、
  2・3 回目 1.11 / 1.08）。段ごとの中央値は目ごとの `widen_step_levels` とログの `widen by step` に出る。
  wear の `calib_result.json` には目ごとに瞳の探し方の診断 `diag` も入る（目の画像がなくても、瞳が見えなかった原因をこれで見分ける）:
  `fps`（フレームレート）、`search_x_min` / `search_xmax`（使った枠の左右）、`normal_pupil_x` / `normal_pupil_y`（普段の段の瞳の位置の中央値）、
  `normal_contrast`（普段の段の、枠の明るさの中央値 − 暗いところ。開発者で 60〜100）、`steps`（段ごとに `frames`・`pupil`・`lid_line`、
  瞳がなかったフレームの理由 `no_blob`〔暗い塊なし。うち落とした塊が `no_blob_edge` 枠の端に触れた / `no_blob_too_big` 大きすぎ /
  `no_blob_shape` 形〕・`refine_failed`〔塊はあったが瞳の縁が取れない〕・`gated`〔閉じたまぶたのしわとして除いた〕、
  `left_edge_pupils`〔枠の左端にかかって見つかった瞳〕・`retried`〔目安なしで探し直した〕・`prior_resets`〔探す目安を忘れた〕）。
  `dev` で残した校正は `~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/calib_… --out x.csv` でそのまま流し直せる。serve のログにも目ごとの見開きの幅としきい値、
  瞳が見えた数と見えなかった理由が 1 行ずつ出る（`journalctl --user -u eyecam | grep 'calib wear'`）
- 保存先: `~/.config/eyecam/calib.json`（user の校正、最後のかぶりの校正、`history`: 成功した `calib wear` ごとの目ごとの見開きの幅 `step`・
  閉じた開き `gap`（虹彩の半径の単位）・虹彩の半径 `r_px`。新しい 100 回分）。`history` がない calib.json は、起動したときに
  `~/eyecam/calib_*/calib_result.json`（成功した wear のもの）から作って保存する（なければ最後のかぶりの校正を 1 件目にする）。
  このヘッドセットの今の中央値は見開きの幅 L 0.20 / R 0.22。serve の起動ログに履歴の中央値が出る
- calib.json と calib_result.json には `"eyes": "anatomical"`（L が左目）が入る。これがない古いもの（2026-10-07 より前）は
  L と R が逆なので、読むときに入れ替える（目ごとの値、`failed_eye`、メッセージの左右）。calib.json は起動したときに一度だけ
  入れ替えて、印を付けて保存し直す
- 映像が 10 秒以上止まったら（HMD を外したら）新しいかぶりとみなして、かぶりの校正と学習した値（レンズの端、虹彩の半径、開いた目の明るさ、
  基準線）を捨てて、もう一度覚える。止まった映像が戻ったとき（止まっていた長さによらない）と、近接センサーが 10 秒以上「かぶっていない」と
  言ったあと「かぶった」に変わったときも同じ。ただし近接センサーのほうは、その「かぶっていない」のあいだずっと目の映像が流れ続けていたら
  （ロックしたままで、1 秒以上どのスロットも変わらないことがなかったら）かぶり直しとみなさない（`livesvc::ProxOff`。外すとふつうは SteamVR が
  アイトラッカーを止めるので映像も止まる。映像が流れたままセンサーだけ下がるのは、センサーが低く読む顔。既定の線は SteamVR 自身の線なので
  そういう下がり方は短いが、前の 20 では、ある人の Frame で、かぶったまま眠った一晩、値の中央値が 17.5 で、10 時間にこの合図が 909 回、
  うち 863 回でかぶり直しとして覚え直していた）。ジャーナルには `proximity: worn again after … but the eye frames kept coming all along` と出る。
  新しいかぶりを数えるのは、映像に両目が見えてから（どちらの目も直近 1 秒の映像の半分以上で瞳が見つかるか、瞳が見つかりにくい目のために
  直近 10 秒の映像の 4 分の 1 以上で見つかる。どちらも映像が 0.25 秒以上途切れたら数え直し。`livesvc::EYES_SEEN_S`）。数えるのと
  ジャーナルの「両目が見えた」はそれまで待つが、目のカメラの覚え直しは待たない: これまでどおり、外したとみなした時点で新しいかぶりとして
  覚え直しを始め（校正は捨てる。映像が止まる前に見えていた目は、開いた目の値を使いながら覚え直す）、待っているあいだの合図でも、前と同じ
  きまり（その前の 10 秒で瞳が見えていた目がなければ）で最初から覚え直す（`livesvc::Away`）。「両目が見えた」はエンジン自身の瞳で決めるので、顔の
  写っていない映像から探す範囲や明るさを覚えたエンジンのままだと、あとの顔の瞳を見落として、いつまでも見えないことがあったため
  （2026-11-29、起動したときに顔にかぶっていなかったあと 7 分）。待っているあいだの合図は同じ 1 回の取り外し。校正を始めたときと
  ［普段の目を覚え直す］は、かぶっているとみなして待ちを終える。2026-11-29、
  机に置いた HMD で近接センサーの値が線をわずかに超え、SteamVR が目のカメラをまた動かして何分も目の写っていない映像が流れ、
  かぶり直しとして数えて校正を捨てていた（その映像では、片方の目に瞳らしいものが見つかることがあっても、もう片方ではほとんど見つからない）。ジャーナルには
  `… counted once both eyes are seen`、`both eyes seen again (fast: …` または `(slow: …`（どちらの入り口か、目ごとの瞳の割合）`): the new wear goes on` と出る（待っているあいだの合図で覚え直すときは `…: learning it again; still waiting to see both eyes …`）。片方の目の瞳が映像の 4 分の 1 も見つからない
  と（カメラにその目が写らないときも）、そのあいだは外したままになる。覚え直しのほうの限界は 4189387 より前と同じ: 机から顔へ映像が
  止まらずに移ると何も覚え直さない。また、合図のときに片方の目に瞳らしいものが直前 10 秒の 2 割以上あって、虹彩の半径の履歴（校正）が
  なくて退けられないと「同じかぶり」のままになる（2026-11-29 19:11 の机では左目が 49%）。一度も校正していない人がそういう机のあとで
  かぶると、机で覚えたエンジンのまま続く（両目が見えれば数えはする）
  どちらの合図でも、その前の 10 秒の映像で瞳が 2 割以上見えていて、エンジンの虹彩の半径が履歴の中央値の 0.75〜1.33 倍
  （履歴がなければ見ない）の目があったら（かぶったままだった。センサーはかぶっていても上・下を見たり見開いたりすると 1〜2 秒 0〜15 に
  落ちる。空の HMD でも瞳らしいものが見つかることがあり、そのあとの校正では右目の半径が 34.5 px〔中央値 56.0〕だった）と、校正中はそのまま。HMD を外したまま起動すると、
  外した HMD の絵から覚えた値（探す範囲が x 117 から、コントラスト 33）がかぶったあとも残り、かぶりの校正で瞳が 486 枚中 5〜162 枚しか
  見つからなかったため（2026-10-24）
- 校正を始めるときは、瞳を探す目安（前の瞳の位置）を消してから始める（かぶりの学習値はそのまま）

### 試作（Python）との一致

`--replay --compat` で、試作の run2.py と同じ手順（レンズ端は 200 フレームおきの平均画像、探索用の虹彩半径は 25 フレームおきの中央値、
400 フレームごとに追跡をやり直す）で 5 セッション × 両目（約 7.6 万フレーム）を処理し、
`eyecam_features_5sess_2026-10-04_01-11-53.csv` と比べた結果:

| 特徴 | 差の中央値 | 1 px 以内（box は 1 階調以内） |
|---|---|---|
| 瞳が見つかったか | 違うのは 1 セッション 0〜15 フレーム | — |
| 瞳の中心・長径・短径 | 0（同じ値） | 99.99〜100% |
| 虹彩の半径 | 0 | 99.98〜100% |
| 上まぶたの皮膚の線 | 0.000〜0.001 px | 98.5〜99.8% |
| 上まぶた（縁） | 0.000〜0.002 px | 98.4〜99.7% |
| 下まぶた | 0.003〜0.009 px | 99.0〜99.9% |
| 虹彩の箱の明るさ | 0 | 98.9〜100% |

GaussianBlur とオープニングは OpenCV とビット単位で同じ（`vision::tests::matches_opencv_on_a_test_image`）。残りの差は、
瞳のまわりを消す楕円の塗り方（OpenCV の多角形近似とこちらの内外判定）の違いから来ている。

### 録画を通して確かめる（`--replay`）

```sh
# 試作と同じ手順の特徴量（一致の確認用）
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_2026-10-03_23-50-19 --compat --out compat.csv
# ライブ処理をそのまま通す。参照セッションから user 校正を作り、別のセッションを最初の 4 段（15 秒）で wear 校正して評価
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_A --fit-user calib_A.json --out full_A.csv
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_B --user-calib calib_A.json --calib-block 4 --out test_A_B.csv
# 校正なし: 1 回目で基準線を覚えてから最初から流し直す（セッションの前に 30 秒かぶっていたことにする）
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_B --user-calib calib_with_history.json --prewarm --out test_auto.csv
# 評価用のつまみ: --no-track（追従しない）、--no-gaze-drop（下を見たときの保持なし）、--no-edge-hold（枠の端で見失った瞳も閉じたにする。CSV の edge_held 列で保持したフレーム）、--no-ext-search（枠の外を探さない。CSV の search_x_min 列が広げた左端、ext 列が 1 なら広げた探索の瞳、2 なら取らなかった瞳、3 なら暗い側の探索〔枠の耳側が暗い装着で、他の探索で瞳が見つからなかったフレームだけ、その明るさに合わせた段差でもう一度探す〕の瞳、4 ならそこで見つけたけど取らなかった瞳、5 なら探し直しの瞳〔全周〕、6 なら探し直しの一部の瞳〔まぶたと箱だけに使い、gaze_pupil 列が 0〕）、--no-fallback（探し直しなし）、--fallback-always（探し直しを、閉じているときも瞳のないときも毎フレーム。--no-fallback でも、塊の半径の 1.9 倍より長い楕円を取らない規則は残るので、出力は探し直しを入れる前とバイト単位では同じにならない）、--wide-curve 0.25,0.5（見開きの曲線）、--widen-sensitivity 0.8（感度で曲線を決める）、--lid-veto（まぶたの拒否権あり。既定はライブと同じでなし。--no-lid-veto は古い評価スクリプト用に残してある。CSV の veto_p 列が CNN の P(open)〔回さなかったフレームは空〕、vetoed 列が 1 なら拒否権を出したフレーム）、--no-small-pupil（明るいところで小さくなった瞳の扱いをなくす。既定はライブと同じで入り: 直前 1 秒に丸ごと見えた瞳が開いた目の 0.85 倍より小さい間は、閉じの線を 1.3 倍に加えて「その間の開いた目の箱（開いた目の長い基準の 1.5 倍まで）+ 長い基準の 0.15 倍」以上にし、0.45 倍より小さくなっていく瞳も、丸ごと見えて直前の瞳から続いていれば 0.3 倍まで取る。settings.json の `small_pupil`。CSV の box_ratio 列が箱と開いた目の長い基準の比、box_rule_ratio 列が閉じの線を 1.3 にそろえた比、gated 列が開いた目の確かめで落とした瞳、small_kept 列が 0.45 倍より小さいのに確かめで落とさずに取った瞳〔確かめが見るフレームだけ〕）、--drop-pupil N,M[,LABEL]（開発用: LABEL の段で 0.5 秒目から M 秒おきに N フレーム続けて、見つけた瞳を落とす。dropped 列が 1 のフレーム）、--lower-lid（下まぶたの持ち上がりの試作。CSV の最後に lower_y・upper_y〔下・上まぶたの線〕・ref_cy〔線を探した瞳の中心の高さ。瞳が見えないときは最後に見えた瞳〕・lower_edge・lower_raise〔下まぶたがふだんの高さよりどれだけ上か、虹彩の半径の単位〕・lower_lid〔0 ふだん〜1 持ち上がった〕・lower_ridge〔下まぶたの縁を暗い線として探した高さ〕・lower_line〔持ち上がりを測った線〕の列が付く。ライブでは settings.json の `lower_lid` が true のときだけ計算して共有メモリに出す。live.rs の `LowerLid`）、--wide-line（見開きの縁の試験。CSV の最後に upper_skin_raw〔いつもの上まぶたの線〕・wide_skin_y〔見つけた縁〕・wide_weak_y〔弱い縁〕・skin_lift〔皮膚の線をいつもの線から何 px 上げたか〕の列が付く。--lower-lid と一緒ならその後ろ。ライブでは settings.json の `wide_line`）
python eval_live.py DIR   # DIR の test_r*_t*.csv を xwear.py と同じ指標で集計（フレームレートは t_cam から測る）
# 遅いカメラのふり: 15 fps の刻みにいちばん近いフレームだけを使う（90 fps の録画なら 6 枚に 1 枚。目の画像はコピーしない）
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_B --resample 15 --user-calib calib_A.json --calib-block 4 --out test_A_B_15.csv
# 校正を流し直す（dev で画像を残した calib_*）: ライブと同じ段の切り方・当てはめで、calib_result.json と同じ中身を書く
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/calib_2026-10-04_03-27-31 --calib wear --user-calib ~/.config/eyecam/calib.json --out wear.json
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/calib_2026-10-04_03-28-05 --calib user --user-calib calib_with_wear.json --out user.json
# パネルの目のプレビューの映像を、録画の速さで流しながら tmpfs のフォルダの preview に書く（終わると消す。上の「目のプレビュー」）
mkdir -m 700 /dev/shm/eyecam-preview
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_B --limit 1800 --out x.csv --preview /dev/shm/eyecam-preview
# ドリフトの記録も書く（下の「ドリフトの記録」。wall_unix は空）
~/.local/lib/eyecam/eyecam-rec --replay ~/eyecam/rec_B --out x.csv --driftlog drift_B.csv
```

`eye_files=anatomical` がない古いセッション（eye_L.raw が右目）は自動で入れ替えて読む。画の位置で L/R を決めていたころの
`slot_camera=1,1,1,1,0,0,0,0` の録画や、`fix_swap.py` をかけた録画（`repaired_swap=1`）も、それぞれのファイルが本当に入っている
目として読む（`--swap` で反転）。どのカメラの画も、前のビルドと同じ向き・同じ処理で流れて、目の名前だけが正しくなる。
上下反転はカメラ（ファイル）についていく: `--swap` でファイルと目の組み合わせを入れ替えても、逆さまのカメラのファイルだけが反転される。
`--swap` で録った録画も、meta.txt の `upside_down_eye`（なければ `swap`）を見て、逆さまのカメラのファイルを反転する。

### 遅いカメラ（`--resample` で 72・45・18・15 fps にした録画）

開発者の録画（90 fps）を `--resample` で間引いて流し直した結果（2026-10-06）。90 fps は間引かない元の録画で、
変える前のビルドと**出力がバイト単位で同じ**（かぶりの校正 14 回 + ユーザー校正 6 回の calib_result.json の値・メッセージ・診断、
下の評価の CSV 15 本、校正なしの CSV 6 本）。

| | 90 | 72 | 45 | 18 | 15 | 15（変える前） |
|---|---|---|---|---|---|---|
| かぶりの校正が通った（14 回） | 14 | 14 | 14 | 14 | 14 | 0 |
| ユーザー校正（6 回、90 で 1 回は理由ありで失敗） | 5 | 5 | 5 | 5 | 5 | 5 |
| 見開きの検出率（widen 中、eye_wide > 0.5） | 0.729 | 0.733 | 0.730 | 0.743 | 0.736 | 0（校正が通らない） |
| 見開きの誤検出（回/分、normal・上下・明暗） | 0.99 | 0.99 | 1.13 | 1.09 | 1.13 | 0 |
| 閉眼の正解率 | 0.994 | 0.994 | 0.994 | 0.991 | 0.989 | 0.981 |
| 細めの正解率 | 0.744 | 0.743 | 0.743 | 0.754 | 0.739 | 0 |
| 普段の段で瞳が見えた割合 | 0.998 | 0.997 | 0.997 | 0.997 | 0.998 | 0.998 |
| 自由に使った 3 分の見開き（回/分、左 / 右） | 2.0 / 1.0 | 2.0 / 1.0 | 2.3 / 1.0 | 2.3 / 1.3 | 1.0 / 1.0 | 0 / 0（基準線ができない） |
| 校正なしの基準線ができるまで（セッションの秒） | 35.5〜37.4 | 35.5〜37.4 | 35.5〜37.5 | 35.7〜37.6 | 35.7〜37.5 | できない（180 秒以上） |

評価は下の「精度」と同じ組み合わせ（参照 × テスト × 目 = 30 通り、最初の 4 段で wear 校正）。変える前のビルドの 15 fps は、
フレーム数で決めていた校正（「90 必要」）が通らず、基準線も 2700 枚（15 fps で 180 秒）を待つので、見開きと細めが出なかった。
72 fps の校正なしでは 1 本（セッション 3 の左目）だけ見開きが出なかった: 最初の 30 秒が見開きの多いプロトコルで、普段と見開きの
皮膚の線の山がほぼ同じ高さ（90 fps でも 117.6 対 116.4）なので、間引いたフレームの組で最頻値が見開きの側に移った。速さのせいではない。

### 精度（5 セッション・4 かぶり、ライブ処理をそのまま通した結果）

xwear.py と同じ設計: かぶりごとに参照セッション（1, 3, 4, 5）から user 校正を作り、別のかぶりのセッションを最初の 4 段（約 15 秒、
lead_in・close・normal・widen）で wear 校正して、残りの段（step >= 4）で評価。参照 × テスト × 目 = 30 通りの平均（カッコ内は最小〜最大）。
右の列は Python 試作の同じ条件（`block`・`gated`・`soft`、xsum_base.txt）。`eye_wide` は Python と同じ EMA 0.35 をかけた値。

| 指標 | Rust（ライブ処理） | Python 試作 |
|---|---|---|
| widen と normal の AUROC（skin_up） | 0.968（0.918〜0.997） | 0.971 |
| eye_wide > 0.5 の検出率（widen 中） | 0.888（0.585〜0.991） | 0.888 |
| eye_wide > 0.5 の誤検出率（normal・上下・明暗） | 0.024（0.010〜0.062） | 0.023 |
| 誤検出の回数（回/分） | 5.5 | 5.5 |
| 閉眼の正解率（close 中） | 0.891（0.556〜1.000） | 0.888 |
| 細めの正解率（squint 中、eye_squint > 0.5） | 0.731（0.011〜0.942） | 0.767 |
| 開いているときに閉眼と出た割合 | 0.001 | 0.001 |
| 下を見たとき細め扱いしない割合 | 0.835 | 0.793 |
| 3 クラス（閉・細・開）の平均正解率 | 0.872 | 0.883 |
| 瞳孔: 暗い vs 明るいの AUROC | 0.994（0.987〜1.000） | 0.993 |
| 瞳孔の直径（明るい / 暗い） | 3.69 / 6.00 mm | 3.69 / 6.00 mm |
| pupil_dilation（明るい / 暗い） | 0.10 / 0.80 | 0.09 / 0.79 |

上の表は最初の移植時（見開きの曲線が幅の半分で 0.5、校正した値を固定）の結果。

瞳の探し方を直したとき（2026-10、上の「ライブ処理」の箇条書き）に同じ評価を直す前と後で比べた: 見開き・閉眼・瞳孔の指標は
すべて同じ（widen と normal の AUROC 0.965、eye_wide > 0.5 の誤検出 1 分あたり 0.99 回、閉眼の正解率 0.994、瞳孔の AUROC 0.992）で、
細めの正解率だけ 0.742 → 0.744、3 クラスの平均正解率 0.910 → 0.911（30 通り）。開発者の 14 回の `calib wear` の録画を流し直すと、
普段の段で瞳が見えたフレームは目ごとに −3〜+6 の違い（最小 423 → 427 / 486）、普段の開き・見開きの幅の差は 0.002 以下。
閉じる段で「閉じている」になったフレームは 2895 → 2964 / 3022 に増え、閉じた開き `ap_cl` の差は 1 目（16-42-21 R: 直す前は閉じる段の
39/108 しか閉じていなかった）を除いて 0.008 以下。
録画の目の位置を枠の左端の側（耳側）にずらすと（ずらして空いた所は元の画のまま）、直す前は 30〜35 px で崖のように見えなくなった（35 px で 28 目中
7 目しか 90 フレームに届かない）が、直した後は 50 px ずらしても 28 目すべて 427 フレーム以上で、校正の値もずらす前と同じになった
（`ap_cl` のずれは 0.05 以下）。上に 60 px ずらすと右目が 28 目中 4 目で見えなくなる（枠の上端 y = 70 に瞳がかかる）のは、直す前と同じ。
耳側の暗い部分が顔と一緒に動かない場合（暗さを元の位置に固定して目だけ 35 px ずらす）は、瞳が暗い部分とつながって、直す前も後も
28 目中 7 目以下しか見えない。

最初に直したときは、目安を忘れた直後の閉じかけでまつげの塊を瞳と取ることがあり（22-40-16 R の閉じる段が 0/107、`ap_cl` 0.474 → 0.585）、
細めの正解率が 0.751 に上がったのもこれで閉じかけを「開いている」と言っていたせいだった。目安なしで見つけた瞳も確かめるようにして直した。

### 枠の外の瞳（広げた探索、2026-10-12）

428279d（前）と広げた探索（後）で、目の映像を残した録画と校正をすべて流し直した（Frame、`--replay`、校正なし）。開いている段・閉じる段は合図の段
（最初の 0.8 秒を除く）、Valve の閉じは開き具合 0.3 未満が 3 フレーム以上続いたところで、カメラがその前後 0.15 秒に閉じたと出していれば「取れた」、
短い閉じは 0.4 秒未満の閉じで、そのうち前後 0.15 秒に Valve の開き具合 0.5 未満があるものを数えた。誤った閉じは Valve 0.6 以上で閉じたと出した 0.3 秒以上の続き。

寝転んだ録画（指示どおり 1 分、右目）:

| 録画 | 開いている段で瞳 | 閉じる段で閉じた | 誤った閉じ |
|---|---|---|---|
| 座って（09:59） | 0.663 → 0.730（normal 0.72 → 0.86） | 0.858 → 0.861 | 0 → 0 |
| 仰向け（10:00） | 0.386 → 0.702（normal 0.46 → 0.96、widen 0.57 → 1.00） | 0.944 → 0.944 | 0.76 秒 → 0 |
| 右を下に横向き（10:02） | 0.090 → 0.646（normal 0 → 0.75、widen 0 → 0.86） | 0 → 1.000 | 6.0 秒 → 0 |

左目はどれも同じ（0.895 → 0.896 など）。広げた探索で見つけた瞳の耳側の縁は `x_min` から最大 16 px 外（中央値 横向き 13・仰向け 8）。
横向きの最後の 4 秒のように、瞳のまわりの虹彩まで暗い部分に入ると広げても見えないが、端で保持で開いたまま（閉じたにはならない）。

座って自由に使った録画（10/9〜10/10 の 3 分 × 7 本、両目。目を外へ向ける試しが多い）:

| | 前 | 後 |
|---|---|---|
| Valve の閉じのうちカメラも取れた | 321 / 341 | 320 / 341 |
| 短い閉じ（Valve も閉じている） | 506 | 504 |
| 短い閉じ（全部） | 1039 | 1018 |
| 誤った閉じ | 23.7 秒（15 回、最長 7.3 秒） | 21.3 秒（11 回、最長 7.2 秒）。増えたものはない |
| 瞳が見えたフレーム（目ごと） | 0.53〜0.83 | 0.53〜0.85 |

短い閉じ（全部）の減った分はほとんど Valve が開いている間のもの（10/10 16:46 の右目 64 → 52 のうち Valve も閉じていたのは 21 → 19）で、
映像では、瞳が枠の端にかかった開いている目だった。Valve の閉じで取れなくなった 1 つは、前も開き終わってから閉じたと出していたもの。
`calib user` の 2 本では、Valve の閉じはどれも前と同じに取れ、細めの段（Valve 0.4 台）を閉じたと読む時間が減った（左目 2.4 → 1.1 秒）。
最初は、広げた探索の瞳からも虹彩の半径を覚えていて、かぶって 3.6 秒のまばたきを落としていた: かぶりの最初は半径の中央値が 2 つの値（56 と 83 px）の
あいだで跳び、箱の大きさはそれで決まる。0.9 秒に端の瞳が 2 つ見つかったことで半秒早く 83 px に跳び、開いた目の箱の明るさが 12% 明るく覚えられて、
閉じた箱が 1.3 倍に届かなかった。いまは広げた探索の瞳は半径の推定に入れない（その瞳の箱とまぶたは、そのとき使っている半径で測る）。

`calib wear` 10 本（映像を残したもの）: 普段の段で瞳が見えたフレームは同じか増え（01:36 R 276 → 465 / 486、00:42 R 472 → 485）、
減った目はない。普段の開き・閉じた開き・見開きの幅の差は 0.008 以下。

`--driftlog` で横向きの録画を流すと、右目の `search_x_min` は 3 秒で 186 → 162 に開き、下を見た段（瞳が x 254 へ）で 176 まで戻って、
前を向き直すとまた 162 に開いた。

### 校正なし（既定）と見開きの曲線の比較

プロトコルは、テストと別のかぶりの wear 校正だけを履歴にして（見開きの幅はその中央値）、`--prewarm` で基準線を覚えてから流した
5 セッション × 両目（見開きの値は参照セッションに依らないので 15 通りでも同じ数字）。自由使用は `rec_2026-10-04_03-45-15`
（合図なしで普段どおり 3 分、意図した見開きなし）。履歴は直前までの Frame の wear 校正 6 回。自動の基準線は覚えたあと（約 35 秒以降）だけ数えた。
検出率・誤検出率はフレーム単位で `eye_wide` > 0.5（エンジンの出力そのまま、EMA なし）。

| 条件 | widen 検出率 | 誤検出率（中立の段） | 誤検出（回/分） | 自由使用 L / R（100 ms 以上の回/分） |
|---|---|---|---|---|
| 以前（曲線 50%、校正を固定） | 0.891 | 1.79% | 5.6 | 0.66 / 1.32 |
| 不感帯 40% + ヒステリシス、校正を固定 | 0.793 | 0.66% | 2.8 | 0.00 / 0.99 |
| 校正で出発 + 追従 | 0.656 | 0.22% | 0.7 | 0.00 / 1.32 |
| 校正なし: 自動の基準線 + 追従 + 下を見たときの保持（曲線 40%〜100%） | 0.632 | 0.21% | 0.7 | 0.00 / 0.41 |
| 同、追従なし | 0.642 | 0.19% | 0.7 | 0.00 / 0.00 |
| 同、下を見たときの保持なし | 0.676 | 0.70% | 2.4 | 1.25 / 0.41 |
| 同、曲線を幅の半分で 0.5 に | 0.791 | 0.72% | 2.0 | 2.08 / 0.41 |
| 同、曲線を幅の 60% で 0.5（30%〜90%） | 0.745 | 0.28% | 1.1 | 0.83 / 0.41 |
| 同、60% で 0.5（35%〜85%） | 0.743 | 0.28% | 1.1 | 0.83 / 0.41 |

- 曲線を書いていない行は 40%〜100%（70% で 0.5）で測った
- 閉眼の正解率 0.994、bright/dark 中に閉眼と出た割合 0.003、瞳孔 AUROC 0.992 はどの条件でも同じ
- この長さ（1〜3 分）では追従のあり/なしの差はほとんどない（追従は、かぶっている間に HMD がずれていくのに備えるもの）

### まぶたの拒否権（`lid_veto`、2026-10-17）

耳側を大きく見ると、まぶたやまつげが瞳にかかって開きが狭く読め、古典の EyeLid が 0.5 を切る（開いているのに半目）。
そこで古典を主にしたまま、`src/veto.rs` の小さな CNN に「開いている」と言えるときだけ低い EyeLid を取り消させる。

**既定は切ってある**（settings.json の `lid_veto` を true にしたときだけ動く。パネルのまぶたタブの「半目の読み直し（AI）」、
つまり `set lid_veto on|off` で入れたり切ったりできる）。学習に使ったのは 1 人分の録画だけで、
切り抜く位置もフレームの決まった場所なので、ほかの人の目で確かめたのは、インサートを付けた人の 1 回ぶんの装着だけ。

- 回すのは、古典の EyeLid < 0.5 か閉じのフレームだけ。入力は正立したフレームの x 150〜360・y 40〜360 を 32×32 に平均したもの。
  3×3 畳み込み 8 層（4〜32 チャネル）を 5 本、logit の平均
- P(open) ≥ 0.98 が 3 フレーム（閉じのときは 10 フレーム）続いたら、EyeLid を 0.75 以上に上げ、EyeSquint を 0、閉じを外す。
  EyeWide はそのまま。エンジンの中の状態（基準線・保持・前の値）には入れないので、出す値しか変わらない
- 重みは `models/veto_S32c4x5.bin`（f32 92,385 個、`include_bytes!` で埋め込む）。SIMD なしの素朴なループ、crate は増やしていない
- 1 回の時間（1 スレッド）: A720 で平均 0.6〜0.75 ms（中央値 0.59、p95 0.8〜1.6）、X4 で 0.36 ms。
  自由使用では片目 1 秒に約 10 回なので、両目で 1 コアの 1〜2%。閉じたままや耳側を見続けると毎フレーム回る（両目で 1 コアの約 13%）
- 録画 26 本（自由使用 11 本、合図・校正 15 本）を拒否権あり・なしで流した結果（日ごとの校正、基準線は種まき）:
  - 自由使用で誤った半目: 5.5% → 2.9%、耳側 20° 超 18.2% → 1.4%
  - 閉じ 0.973、細め 0.879、見開き 0.878 は変わらない。下を見た段の半目 1.2% → 0.2%
  - まばたき: 自由使用 475 回のうち、古典が拾ったきれいなまばたきは 1 つも失わず、遅れも 0 フレーム（失ったのは、まばたきの前から
    古典が低かった 1 回だけ）。合図の 40 回も同じ
  - 取り消さなかったフレームの出力と、EyeWide・瞳はすべて、拒否権なしとバイト単位で同じ。校正の流し直しの結果も同じ
  - 重みはこの録画も含めて学習したもの。日ごとに抜いて学習した 5 本で同じ規則を当てると 3.0% / 1.4%、細め −0.1 pt で、ほぼ同じ
- 2026-10-26 に重みを入れ替えた（ファイル名・ネットの形・前処理・規則は同じ）。学習データは同じ開発者の録画に、白い帯・暗さ・
  ±10 px のずらしを描き足したもの。上の数字は入れ替える前の重みのもの
  - 前の重みは、レンズの白い帯や明るいところがある映像で閉じを「開き」と読み、閉じや細めを消していた。インサートを付けた人の録画では
    閉じの 14%、細めの半分が消えた。新しい重みでは、帯 35% と暗さ＋帯の映像でも、その録画でも、閉じと細めを消さない
  - そのかわり、日ごとに抜いて評価すると、元の映像で誤った半目が 2.98% → 3.11% と少し増える

### 暗い映像（度付きレンズなど、`feat::Levels`、2026-10-18）

度付きレンズのインサートが IR をさえぎると、目の映像は暗く、コントラストも低くなる。瞳を探すしきい値（枠のいちばん暗いところ +14 / 22 / 32）、
瞳の縁に要る段差（14）などの決まった階調は開発者の録画で決めたもので、暗い映像ではそのまま使えない。
録画を暗くして流すと、まずこのしきい値、次に瞳の縁の段差で崩れた（0.7 倍でもう瞳の検出 88.8% → 79.0%、細め 0.879 → 0.697）。

- レンズ端と枠の左端を出すのと同じ列平均（かぶりの最初 20 秒）から、いちばん暗い列（レンズの黒）と、虹彩のまわり（x 200〜330）で
  いちばん明るい列を取る。その幅に合わせて階調の段差を縮め、黒が浮いていれば（12 より上）階調そのものも持ち上げる。
  虹彩の box と開いた目の比（1.3 倍で閉じ）は、元の明るさに戻した値で比べる
- 幅が 136 以上なら何も変えない（開発者の録画 26 本のうち 25 本は、かぶりの最初のフレームから 139.7 以上）。116 以下なら
  ふつうの幅 166 との比をそのまま使い、その間はなめらかに 1 へつなぐ
- 録画 26 本を暗くして流した結果（拒否権なし。瞳の検出は開いた目のフレーム、誤った半目は自由使用。ノイズはセンサーと同じ σ 3 を足した）:

  | 映像 | 瞳の検出 | 誤った半目 | 閉じ / 細め / 見開き |
  |---|---|---|---|
  | 元のまま | 88.8% | 5.5% | 0.973 / 0.879 / 0.878 |
  | 0.5 倍 + ノイズ: これまで → いま | 59.3% → 88.3% | 22.4% → 5.5% | 0.844 / 0.453 / 0.649 → 0.929 / 0.875 / 0.866 |
  | 0.35 倍 + ノイズ: これまで → いま | 28.6% → 84.2% | 47.6% → 7.2% | 0.488 / 0.189 / 0.212 → 0.889 / 0.845 / 0.808 |
  | コントラスト 0.5 倍 + ノイズ: これまで → いま | 58.6% → 88.9% | 13.8% → 6.1% | 0.859 / 0.737 / 0.753 → 0.976 / 0.836 / 0.860 |

- 元の明るさでは 26 本中 25 本の出力が 1 バイトも変わらない。最初の 5 秒が暗い 1 本だけ、その間のレンズ端と階調が変わり、
  そのあとの値も少しずれる（全体で誤った半目 +0.001 pt、自由使用のまばたきの検出 94.3% → 94.7%）。校正の流し直し 10 本は同じ
- インサートの縁で反射した IR が、映像の鼻側に白く飛んだ縦の帯になることがある（列平均 240 以上。開発者の録画は 180 まで）。
  帯がレンズの黒い縁を隠すとレンズ端が帯の向こうに見つかり、虹彩の box が帯まで入って閉じを取りこぼす（帯の縁が虹彩の縁にある
  25% の帯で、自由使用の閉じの取りこぼし 1 目 1 分 0.43 → 1.16 回）。帯の始まり（± 8 px）をレンズ端にし、明るさの幅は帯でない列で
  測る: 取りこぼし 1.16 → 0.43 回、細め 0.782 → 0.928、見開き 0.721 → 0.883。暗さと帯が重なった映像（0.5 倍 + ノイズ + 鼻側 25%）でも、
  瞳の検出 57.7% → 86.8%、細め 0.347 → 0.926。そのかわり誤った半目は 5.8% → 9.0% に上がる。
  帯の縁が x 280 より内（虹彩にかかる 35% の帯など）なら、瞳を探す場所が要るので何もしない（その映像は v0.8.0 と同じ）。
  帯がなければ何も変わらない
- 瞳が欠けずに見えているのに、上まぶたの線が瞳の中心から瞳の短半径 b の 1.2 倍より下に見つかったときは、瞳の上（瞳の上の縁から
  2 px 上まで）でもう一度探し、そこで見つかった線の inlier の割合が同じか高ければそちらを使う（`ABOVE_PUPIL_B`）。
  0.8.2-beta.3 までは 0.5 倍だった。大きく見開いた目では、最初の線がぼけた瞳の上の縁（中心から 1.05〜1.21 b）に乗ることがあり、
  0.5 倍では探し直しが一度も走らず、開いた目が半目と読まれていた（度付きインサートを使っている人の録画 2 本、見開きの段で
  EyeLid が 0.5 未満になったフレーム 左 37.1% / 右 15.8% → 5.0% / 3.6%、見開きの検出 0.592 → 0.917）。
  開発者の録画 26 本と校正 10 本では、誤った半目・細め・まばたき・細めが開いたと読まれる割合が 0.5 倍と同じ（Frame での流し直しでも
  16 本・33 万フレームのうち上まぶたの線が変わったのは 270 フレーム〔0.08%〕、EyeLid が 0.1 より動いたのは 2 フレーム〔最大 0.13〕、
  閉じの判定が変わったフレームはなし）。1.3 倍だと開発者の細めのフレームの 61% で
  探し直しが走り、1.4 倍で細めの検出が 0.47 pt 落ち、まばたきも 1 回取りこぼす（浅い細めで瞳の上をかすめるまぶたを、上のしわや
  まつ毛に取り替えはじめる）ので 1.2 倍にしている
- ソフトで明るさを上げるスライダーは要らない。暗い映像を 2 倍にしても同じくらいまで戻るが、それは決まった階調が合うようになるからで、
  その倍率はこれが映像から出す。元の明るさで 1.5 倍にすると白飛びで閉じが 0.973 → 0.941 に落ちる

### 探し直しの瞳（2026-11-28）

開発者の録画 7 本（2026-10-17 widen、11-02 widen_nolight、11-14 自由、11-18 半目、11-19 の目合わせ・ズレ測り・かぶりテスト〔半目・細める・笑う・閉じる・1 分細めたまま〕）を、
`--user-calib`（ライブの校正）`--prewarm --lid-veto --widen-sensitivity 0` で流し直した（14 の目。前 = 0.11.0-beta.2、後 = これ）。
ここの数は開発者の目だけのもので、提案した人の録画の数（耳側 10〜30° で瞳が見つかった割合 20〜62% → 96〜98% など）とは別。

| | 前 | 後 |
|---|---|---|
| 瞳が見つかった割合（14 の目の合計） | 0.805 | 0.842 |
| 2 周期のフレーム（視線に渡す瞳だけ） | 1582 | 1427 |
| 1 分細めたままの後半 30 秒、左目を閉じて送った割合 | 25.0% | 9.8%（15 fps 42.0% → 6.0%） |
| 10-17 の squint の段、右目を閉じて送った割合 | 22.6% | 12.9% |
| 1 フレーム 1 目の処理（2 回流した短い方の平均、4 本） | 0.97〜1.27 ms | 0.98〜1.43 ms（+1〜12%） |

- 広げた探索・暗い側の探索の瞳は前とほぼ同じ数（10-17: 234 → 228、121 → 119 / 353 → 350、461 → 460。探し直しはそれらのあとに走る）
- 合図で閉じた段・校正の閉じる段では、どちらも瞳を 1 つも見つけず、閉じたと読む割合も同じ。両目のまばたきでカメラが閉じたと読んだものは 1 つを除いて同じ
  （11-18 の半目の録画の右目で 1 つ。前後に瞳が見えていて、たぶん半目を Valve が閉じたと読んだところ）。
  11-13 の校正は、前は左目の閉じる段を閉じたと読めず（閉じる直前の片側だけの 33 px の楕円で箱がずれていた）、`ap_cl` 0.774 → 0.137
- かぶり校正 6 本の `b_n`・`b_w`・`ap_n` は ±0.003 以内、ユーザー校正 3 本の細め・下を見たときの値は最大 5%、明るさの段の瞳の大きさ（`pd_min` / `pd_max`）は ±0.001 以内
- 覚えた値: 1 分細めたままの左目で、開いた目の瞳 20.3 → 20.1 px、虹彩の半径 45.6 → 42.9 px
- 目合わせ・ズレ測りの録画（11-19 19-50 / 19-51）は、視線に渡す瞳のあるフレームが前と同じで、その中心も 19-51 の左目の 2 フレーム（5238 フレーム中）を除いて同じ。眼球のフィルターの向きは 19-50 で同じ、19-51 で差が p95 0.002°・最大 0.25°
- 瞳のないフレーム（両目の合計）は 3.05〜3.63 → 3.15〜3.71 ms
- 処方レンズのインサートを使う 2 人目のテスターの録画（2 本）でも、リプレイではほぼ同じで、細めた目が閉じと読まれることは減った
- まだ: 11-19 の 1 分細めたままの左目は、一部の瞳を含めた 2 周期が 15 → 444（視線には渡さないので、視線に渡す瞳では 15 → 42）。10-17 の下を見る段の左目で、カメラが閉じたと読む割合 21 → 27%（送る値は同じ 9.4%）

### 見開きの縁（試験中、`wide_line`）

settings.json の `wide_line` が true のときだけ動く（既定 false。false なら出力は入れる前とバイト単位で同じ）。外から提案された考え方を、
こちらの探し直しの瞳の上に組み直したもの。

- 上まぶたを上げると、いつもの線を探す帯に、弱い弧（まぶたの縁）と、その少し下の強い弧（あらわになった白目と虹彩の上端の境）が並び、
  いつもの線は強い方に乗るので見開きが読めないことがある。いつもの線が瞳の中心から 0.75〜1.06 R にあり、その線のコントラストが低く
  （0.09 以下）、線の下の虹彩が線の上の皮膚に比べて明るいときだけ、その上の、上が水平な帯でまぶたの縁をもう 1 本探す（`feat::Extractor::wide_line`）。
  弱い縁（`wide_weak_y`）は、保持が始まっているあいだだけ使う
- 縁はフレームの一部でしか見つからないので、見つかる割合が上がると保持して、見つからないフレームも縁の高さ（瞳の中心から）を皮膚の線にする
  （`live::WideLine`）。保持は、しっかりした縁（`wide_skin_y`）で、しかもここ数秒（0.5〜3 秒前）に同じ高さ（0.05 R 以内）で見た縁がないときだけ始める。
  上がっていないまぶたの上で動かないしわは、同じ高さで何度も見つかるので保持を始めない。この「見たことのある高さ」は、保持していないときに見えた縁だけで
  覚え、保持が始まると忘れる（同じ高さで続けて見開いても 2 回目が新しくなる）。瞳のないフレームと、探し直しの一部の瞳のフレームは覚えず、
  かぶり直し・覚え直しで忘れる。視線をそらしたときは保持をやめるが、覚えた高さは残す（そらす前に見えたしわは、戻ってもまだ見たことのある高さ）
- いつもの線そのものが 1.06 R より上（もう上がったまぶた）なら、保持を続けるだけで、始めはしない
- 視線がいつもの角度から 15° 以上ずれている間と、いつもの線が基準線より 0.1 R 以上下（細め）の間は使わない。保持が終わると、保持していた高さも忘れる
- 探し直しの一部の瞳のフレームでは縁を探さず、保持にも瞳のないフレームとして数える
- 開いた目の基準線（`b_n` とその追従）は、持ち上げた線ではなく、いつもの線から覚える（試験のオンとオフで同じ）
- 瞳の上の探し直しは、試験がオンのときだけ、瞳の短半径ではなく瞳の高さ（立った楕円なら長半径）を測り、瞳の幅しかない線（inlier の数が瞳の長径の
  1.25 倍以下）もどの高さでも探し直す。オフなら今までどおり
- パネルの目のプレビューは、上まぶたの線を皮膚の線を測ったところ（持ち上げた高さ）に描く。開き（`aperture`）を測る縁の線は今までの線のまま
- 校正（かぶり校正・ユーザー校正）のあいだは試験を切って測る（オンで校正しても、オフにしたら前と同じ）。リプレイの `--calib-block` は録画を流す処理の
  なかで測るので、皮膚の線はいつもの線から取るが、試験のときの瞳の上の探し直しの違いは残る
- しきい値は提案した人の録画から決めたもの。顔によっては、コントラストの関門で帯の探索がほとんど動かない（そのときは今までの線だけ）
- 新しい高さの規則が守るのは保持の始まりだけで、しわが見え続けているあいだだけ。記録が空になるたび（3 秒見えなかったとき、保持が始まったとき、
  かぶり直し・覚え直し）、しわにはまた 0.5 秒の間がある。保持が始まってからは記録を見ない
- 縁が見つかるのがフレームの 4 分の 1 くらいより少ない本当の見開きは、最初の 0.5 秒で保持に届かないことがあり、そのあとは自分の縁が
  「見たことのある高さ」になって取られない

### 見開きの感度（`widen_sensitivity`）

パネルから `set widen_sensitivity <0〜1>` で変えられる。見開きの幅を step として、`eye_wide` が上がり始める点（不感帯の端）と 0.5 に
なる点を、0 と 1 のあいだで直線に動かす（1 になるのは「上がり始め + 2 ×（0.5 の点 − 上がり始め）」）。ヒステリシス（0.5 超えが
100 ms 続くまで 0.3 で頭打ち）と下を見たときの保持は感度に関係なくそのまま。

| 感度 | 上がり始め | 0.5 | 1 | widen 検出率 | 誤検出率 | 誤検出（回/分） | 自由使用 L / R（回/分） |
|---|---|---|---|---|---|---|---|
| 0（いちばん厳しい） | 40% | 70% | 100% | 0.632 | 0.21% | 0.7 | 0.00 / 0.41 |
| **0.5（既定）** | 32.5% | 60% | 87.5% | 約 0.745 | 約 0.28% | 約 1.1 | 約 0.83 / 0.41 |
| 1（いちばん敏感） | 25% | 50% | 75% | 0.791 | 0.72% | 2.0 | 2.08 / 0.41 |

（校正なし・自動の基準線 + 追従 + 下を見たときの保持で、上の比較と同じ評価。0.5 の行は、0.5 の点が同じ 60% で上がり始めが 30% と 35% の
2 つの曲線を測った値（0.745 / 0.743 で、ほかもほぼ同じ）で、その間にある。）感度を上げるほど見開きを取りこぼさなくなるが、
普段の何気ない目の動きでも見開きが出やすくなる。

途中で直したこと: 最初は虹彩の半径を校正後も推定し続けていて、セッション 1・2 の右目で校正中（67.9 px）とその後（63.4 px）が 7% ずれ、
見開きの誤検出率が 0.11 になっていた。今は校正した半径をそのかぶりの間固定している（試作の block 校正と同じ）。

`calib user` の検査は、参照 4 セッション中 3 つで引っかかった（オフラインの評価では警告だけにして続行）:
左右の差（下を見たとき 0.39 と 0.33。これを受けて左右の差は警告だけにした）、右目で下を見ても開きが変わらない
（1.54 / 普段 1.47。本当に下まぶたの検出が失敗している例で、今もやり直しになる）。

## sudo なしで使う（自動 grab と systemd）

毎回の `sudo ~/.local/lib/eyecam/eyecam-grab` をなくすための、一度だけの設定。

### 1. eyecam-grab をインストールする（一度だけ sudo）

```sh
cd ~/eyecam-src
sudo ./install_grab.sh                        # 隣の eyecam-grab（なければ ./target/release/eyecam-grab）を入れる
sudo ~/.local/lib/eyecam/install_grab.sh      # install_user.sh で入れたもの（隣の eyecam-grab が入る）
sudo ./install_grab.sh target-next/release/eyecam-grab   # ビルドしたものを指定するとき
```

`/home/.eyecam/eyecam-grab`（ファイルもディレクトリも root 所有・0755）にコピーして、`setcap cap_sys_ptrace=ep` を付け、
`getcap` で確かめて sha256 を表示する。

- **なぜ /home か**: SteamOS の `/var` は A/B スロットごとの 256 MB のパーティション（var-A / var-B）で、OS のアップデートで
  スロットが切り替わると中身が見えなくなりうる。アップデートしても残るのは `/home` パーティションだけなので、その中の、ユーザーが
  書き込めない root のディレクトリに置く（`/home` は nosuid ではないので、ファイル能力が効く）
- 取り除く: `sudo ./install_grab.sh --uninstall`
- 更新: eyecam-grab を作り直したら、同じコマンドをもう一度（中身を確かめてから）。書き換わったファイルは能力が消えるので、
  ユーザーが勝手に差し替えたり書き換えたりしたものが能力を持つことはない

### 2. eyecam-rec --serve が自分で grab する

`--serve` は waiting_fds のとき、インストール済みのコピーを確かめて（root 所有・root 以外は書けない・root のディレクトリ・
シンボリックリンクではない・`security.capability` に CAP_SYS_PTRACE の permitted と effective がある）、アイトラッカーが動いていれば
5 秒おきに起動する。grab から受け取るのは、root から（手動の sudo）か、自分が起動したその子プロセス（SO_PEERCRED の pid が一致）
からの接続だけ。status.json の `auto_grab`:

| 値 | 意味 |
|---|---|
| `missing` | インストールされていない（`message` は「パネルの「目のカメラ」タブで、目のカメラの道具を入れてね」。手で `sudo ~/.local/lib/eyecam/eyecam-grab` してもいい） |
| `no_cap` | 置いてあるが能力が付いていない |
| `unsafe: …` | root 所有でない・書き込める人がいる、など。使わない |
| `waiting_tracker` | アイトラッカー（SteamVR のアイトラッキング）が始まるのを待っている |
| `trying` | 起動した |
| `ok` | 自動の grab からバッファを受け取った |
| `failed: …` | 失敗（理由つき）。5 秒後にまたやる |

アイトラッカーが再起動したときも、自分で取り直す。

### 3. systemd で常駐させる（sudo なし）

```sh
cd ~/eyecam-src
./install_user.sh                 # ~/.local/lib/eyecam に eyecam-rec・eyecam-grab・install_grab.sh・protocol_*.txt を入れて、eyecam.service を有効にして起動
./install_user.sh --bin target-next/release   # ビルド先を指定
./install_user.sh --uninstall     # 止めて取り除く
journalctl --user -u eyecam -f    # ログ
```

`eyecam.service`（`systemctl --user`）は `~/.local/lib/eyecam/eyecam-rec --serve` を `Restart=on-failure` で動かす。
更新は同じ `./install_user.sh`（動いている eyecam-rec は名前の付け替えで置き換えてから再起動する）。プロトコルは
`eyecam-rec` と同じディレクトリの `protocol_<名前>.txt` を先に探し、無ければ `~/eyecam-src` を見る。

### セキュリティの考え方

- root で常駐するデーモンも、sudoers の書き換えも使わない。特権は「eyecam-grab という 1 ファイルが持つ CAP_SYS_PTRACE だけ」
- CAP_SYS_PTRACE があれば、`kernel.yama.ptrace_scope=1` の下でも、ほかのプロセスの fd を `pidfd_getfd` で写せる。eyecam-grab が
  それを使うのは、身元を確かめた Valve の eyetracking（exe のパスと uid 1000）の udmabuf だけ。渡す相手は
  「`/run/user/1000/eyecam.sock` で待っている uid 1000 のプロセス」で、それが eyecam-rec かどうかまでは確かめない
  （同じユーザーのほかのプログラムがそのソケットを作れば、そちらが受け取れる）。アタッチ・停止・メモリの読み書きはしない
- 能力つきのプログラムは secure-exec で動く（LD_PRELOAD などの環境変数は効かない）。eyecam-grab は環境変数も自分の uid も見ない
- ファイルは root 所有でユーザーは書き換えられず、書き換えれば能力は消える。どのユーザーのプロセスでも実行はできるが、
  できることは「uid 1000 のソケットへ eyetracking のバッファ（目のカメラの映像が通る）を渡す」ことだけ。つまり steamos
  ユーザーとして動くプログラムなら、目の映像を受け取れる
- 入れ直し・取り除きでは、ファイルを置き換える前に `setcap -r` で能力を外す（古いコピーが別の名前で能力を持ったまま残らないように）
- install_grab.sh が入れるのは `~/.local/lib/eyecam/eyecam-grab`（steamos が書き換えられる場所）。steamos ユーザーとして動く
  悪いプログラムがあれば、sudo の前にこのファイルを差し替えられる（install_grab.sh 自体も同じ場所にあるので、隣にハッシュの
  一覧を置いても守れない）。気になるときは、install_grab.sh が最初に出す sha256 を、リリースに書かれた値と比べてから
  パスワードを打つ

## ビープの合図（`--cues`、常駐モードの録画・校正も同じ）

| 合図 | 意味 |
|---|---|
| 短 1 回（高い音） | lead_in（準備。これから始まる） |
| 短 1 回 | normal（ふつうに開ける） |
| 短 2 回 | widen（見開く） |
| 短 3 回 | close（閉じる） |
| 長 1 回（中くらいの高さ） | squint（細める） |
| 長 1 回（高い音） | look_up（上を見る） |
| 長 1 回（低い音） | look_down（下を見る） |
| 長 2 回（高い音→低い音） | look_left（自分から見て左を見る） |
| 長 2 回（低い音→高い音） | look_right（自分から見て右を見る） |
| 短 2 回（とても高い音） | bright（明るいものを見る） |
| 短 2 回（低い音） | dark（暗いものを見る） |
| 長 2 回（低い音） | 終わり |

`protocol_widen.txt`（83 秒）: lead_in 3 秒 → (close 2 秒, normal 5 秒, widen 5 秒) × 3 → squint 5 秒 → look_up 5 秒 → look_down 5 秒
→ normal 5 秒 → 瞳孔チェック: bright 8 秒 → dark 8 秒 → bright 8 秒。

`protocol_contrib.txt`（93 秒。全体の光なし。パネルの「細めの学習用に撮る」が `start contrib` で撮る、半目の見分けの学習用）: lead_in 3 秒 →
normal 10 秒（かぶったばかりでも明るさの合わせと古典の処理が落ち着くまで）→ (close 3 秒〔学習に使うのは閉じて 1.0 秒たってから〕,
normal 4 秒, squint 4 秒〔まぶしいときのように細める。閉じない〕, normal 4 秒, widen 4 秒) × 3 → look_up 4 秒 → look_down 4 秒 →
look_left 4 秒 → normal 3 秒 → look_right 4 秒 → normal 4 秒。左右は本人から見た向き。

瞳孔チェックのあいだは目を開けたまま、bright の合図で明るい画面（白っぽい SteamVR ホームやダッシュボードなど）を、
dark の合図で暗い画面（暗いシーン、ダッシュボードを閉じた真っ暗な状態など）を見る。目は閉じないでね（瞳孔の大きさの変化を見るため）。
自分で作るときは 1 行に `秒数 ラベル`（`#` 以降はコメント）。上の表にないラベルは長 1 回（中）。
`--seconds` を省くと、録画時間はプロトコルの長さ + 1.5 秒になる。
音は `pw-play`（なければ `paplay` / `aplay`）で鳴らす。音量は `--volume 0..1`（既定 0.25）、鳴らさず記録だけなら `--no-beep`。

## できるファイル（`~/eyecam/rec_YYYY-MM-DD_HH-MM-SS/`）

| ファイル | 中身 |
|---|---|
| `eye_L.raw`, `eye_R.raw` | 400×400 の 8bit グレーを記録順にベタ書き（1 フレーム 160000 バイト、ヘッダなし、無反転。左目のカメラの画は上下逆さまで、そのファイルは meta.txt の `upside_down_eye`）。eye_L.raw が左目（`eye_files=anatomical` がない 2026-10-07 より前の録画は逆） |
| `frames.csv` | 1 フレーム 1 行: `index, eye, eye_index, slot, t_cam, t_raw, t_copy, valve_seq`。`eye_index` がその目の raw の何枚目か。`t_cam` はカメラのタイムスタンプ（スロットのヘッダに入っている）、`t_raw` はスロットが書き換わり始めた時刻、`t_copy` は読み終えた時刻 |
| `headers.bin` | フレーム直前の 64 バイトヘッダの生データ（frames.csv と同じ順）。先頭 8 バイトが `t_cam`（u64、ns）、残りは今のところ 0 |
| `valve.csv` | Valve のサンプル 1 件 1 行: `valve_seq, t_seen, sample_time, producer_state, sample_flag, open_l/r, gaze_l/r, cov, fix, pre_l/r, precov, extra_0..7` |
| `cues.csv` | 合図ごとに `index, t_raw, t_rel, label, seconds, beep` |
| `meta.txt` | ロック時の状態（バッファ、スロット位置、どのスロットがどの目か、スロットごとの枠合わせ、プロトコル、Valve の shm 版など）と終了時の集計。最後まで録れなかったとき（stop、Ctrl-C、映像が戻らない、ディスク不足、トラッカー終了）は `aborted=1`、最後まで録れたら `aborted=0` |
| `lock_dump.bin` | ロックした瞬間のリング周辺の生メモリ（約 2 MB）。枠合わせやヘッダの形をあとで検証する用 |
| `calib_result.json`, `calib_samples.csv` | 校正のときだけ（`calib_YYYY-MM-DD_HH-MM-SS/`）。「ライブ処理 › 校正」参照 |
| `glints.csv` | `--serve` の録画で、グリントを追っているときだけ（settings.json の `glints`、または `glint template` のあと。ライブ処理がフレームを見ているあいだ）。1 眼 1 フレーム 1 行で、ライブ処理とグリントの追跡がそのフレームに出した値: 瞳の楕円（中心・半径 2 つ・長軸の向き）、瞳の大きさ、虹彩の半径、まぶた、見つけたグリント全部（最大 10 個、明るい順に x・y・面積・最大の明るさ）、使っている型とそのずれ、追えたか・パターン全体で探し直したか（列は下）。数字だけで、画は入らない。`--replay … --glintlog FILE` で、録画からも同じものを作れる |

**プライバシー**: 目の映像（`eye_L.raw`, `eye_R.raw`）とそれを含みうる生データ（`headers.bin`, `lock_dump.bin`）が残るのは、自分で始めた録画（`start`）だけ。
校正は settings.json で `"dev": true` にしていない限り映像を書かず、小さなテキスト（結果の値・フレームの時刻・Valve の推定値）だけを残す。
常駐中は systemd の journal（`journalctl --user -u eyecam`）にも書く: 30 秒ごとの処理の集計（左右の瞳孔の差を mm で含む）と、
校正のたびの結果（目ごとの測った値）。映像は書かない。どれも Frame の中だけで、どこにも送らない。

時刻はぜんぶ CLOCK_MONOTONIC_RAW の秒。Valve の `sample_time` も、カメラの `t_cam` も同じ時計なので、そのまま突き合わせられる
（`t_cam` はスロットが書き換わり始めてから約 6.5 ms 後の値。読み終えるのはその約 4 ms 後）。
`frames.csv` の `valve_seq` は、そのフレームを書いた時点で最後に見た Valve サンプル。

`glints.csv` の列（`eyecam::glintlog::header()`、値のないところは空）: `t_cam`（カメラの時刻。frames.csv の `t_cam`、
Valve の `sample_time` と同じ時計）、`t_mono_ns`（同じフレームの CLOCK_MONOTONIC の ns。ライブの値のその目の時刻と同じで、
frameeyeosc が自分のサンプルと一緒に読む値。`--replay` では空）、`wall_unix`、`eye`（L / R）、`frame`（その目のフレームの数。
ライブの値の `frame_count`）、`valid`、`ok_pupil`、`pupil_cx`・`pupil_cy`・`pupil_a`・`pupil_b`・`pupil_angle_deg`（瞳の楕円。
正立の画の px、a ≥ b は半径、向きは長軸の +x から +y への角度）、`pupil_vis`、`pupil_ratio`・`pupil_mm`・`pupil_dilation`、
`iris_r`・`iris_n`（このフレームで測った虹彩の半径とその点の数）、`r_used`（使っている半径）、`closed`・`lid`・`wide`・`squint`・
`confidence`、`upper_skin_y`・`upper_y`・`lower_y`（瞳の列でのまぶたの線、px）、`skin_up`・`aperture`、`valve_open`・
`valve_pitch`、`wear_t0`（このかぶりの最初のフレームの時刻）、`template_id`・`template_t`・`template_mono_ns`（グリントの型）、
`tracked`・`relocked`・`matches`・`since_good`・`offset_x`・`offset_y`（型からのずれ）、`glints`、`g0_x`・`g0_y`・`g0_area`・
`g0_peak` … `g9_*`、最後に `limbus_r`・`limbus_n`（同じ光線のうち、いちばん大きくまとまった組の半径とその点の数。x の大きい側の光線は虹彩を出て最初に明るくなるところを取る。それより手前のもっと弱い明るくなりかたのほうが走る虹彩の半径に近ければ、そちら。水平に近い光線が
2 本入っていない組は、まぶたの縁とみて使わない。ライブの値の `iris_r` がパネルの IPD の目安に渡す半径）。虹彩の中心は持っていない（虹彩の半径は瞳の中心のまわりで測る）。書くのは専用のスレッドで（ライブ処理は
その行を渡すだけ）、録画が終わると閉じる。1 GB で書くのをやめる。1 時間でおよそ 250 MB。meta.txt の終わりに
`glint_rows`・`glint_bytes`・`glint_full`。

`protocol_widen.txt` 1 回（約 85 秒）で約 2.5 GB、2 分の録画で約 3.3 GB（90 fps × 2 眼の見積もり）。空きが 1 GB を切ったら止める。

### L と R が逆のセッション（a417dab までのビルド）

a417dab までは、画が左寄りのカメラを L にしていた（FrameEyeCameraFeed の規則）。これは顔の位置しだいで変わり、
`rec_2026-10-04_00-41-34` は `slot_camera=1,1,1,1,0,0,0,0`（アドレスの大きい方のカメラが L）になっている。
当時はこれを逆だと思っていたけど、2026-10-07 にわかったとおりアドレスの大きい方は本当に左目なので、この録画の eye_L.raw は左目。
`--replay` はどの録画も目を正しく読むので、ファイルを直す必要はない。`fix_swap.py` はこういう録画を当時の名前
（アドレスの小さい方が L）にそろえるもので（まずコピーで試してね）、`eye_files=anatomical` の録画には断る:

```sh
python fix_swap.py rec_2026-10-04_00-41-34
```

eye_L.raw と eye_R.raw を名前の付け替えで入れ替え、frames.csv の eye 列の L/R を入れ替えて、meta.txt に `repaired_swap=1` を書く。
2 回目は断る（`--force` で入れ替え直し）。

### 古いセッション（09fbf3d までのビルドで録ったもの）

枠合わせのバグで、**スロット 0–3 の目（右目。当時の名前ではふつう L）が 64 列ずれて保存されている**。左端 64 列が欠けて、右端 64 列はパディング（真っ黒）。
復元はできない（欠けた列はファイルに入っていない）。スロット 4–7 の目は正しい。
そのころの `frames.csv` の `h0..h15` も、L 側はピクセル、R 側はタイムスタンプを float として読んだだけで意味はない。
見分け方: `meta.txt` に `framing=per_slot` が無ければ古い。convert.py も注意を出す。

## オプション

```
--serve            常駐モード（上の説明）
--fake             中身なしの常駐モード（パネル開発用。--serve を含む）
--fake-search R    --fake で、映像が見つからないままにする（R は status.json の search: not_worn / no_video / one_eye）
--fake-calib E     --fake で、calib wear が目 E なしで通る（L / R）か、失敗する（LR）
--fake-camfps N    --fake で、カメラの速さを N にする（status.json の cam_fps と、fake の校正の枚数・メッセージ。既定 90）
--run-dir DIR      status.json と ctl.sock の置き場所（既定 /run/user/1000/eyecam）
--seconds N        録画時間（既定 120、プロトコルがあればその長さ + 1.5）
--out DIR          保存先（既定 ~/eyecam）
--cues FILE        1 回録るモードで、ビープの合図を鳴らして cues.csv に記録
--swap             L と R の名前を入れ替える（上下反転はカメラについたまま。ふつうは要らない）
--wait-grab N      eyecam-grab を待つ秒数（既定 600。--serve は無期限）
--wait-lock N      映像が見つかるまで待つ秒数（既定 300、外して再探索するときも同じ）
--prox-min V       近接センサーがこの値を 1 秒続けて超えたら装着中とみなす（既定は SteamVR 自身の線: vrserver のログの proxfar の
                   0.8 倍、proxfar 9 なら 7.2。ログに無ければ 20）。映像を探す間隔と、status.json の search に使う
--allow-one-eye    片目しか流れていなくても録る（どちらの目かわからないので L と呼び、画は反転しない）
--full-width       512 バイトの行のまま保存（パディング込み。枠合わせを疑うとき用）
--no-beep / --volume V
```

## セキュリティ: root で動く部分がすること・しないこと

`eyecam-grab`（`src/bin/eyecam-grab.rs`、約 200 行、依存は libc だけ）を sudo で動かす前に読んでね。

**すること**
1. `/run/user/1000/eyecam.sock` が uid 1000 所有のソケットか確かめる（シンボリックリンクは拒否）
2. `/proc` から、実行ファイルがちょうど `/opt/steamvr/tools/eyetracking/bin/linuxarm64/eyetracking` で、uid が全部 1000 のプロセスを 1 つだけ探す（0 個・複数なら中止）
3. そのプロセスの fd のうち、fdinfo に `exp_name: udmabuf` とある DMA-BUF だけを選ぶ（今は 16 MiB と 32 MiB の 2 本）
4. `pidfd_open` + `pidfd_getfd` でその fd だけを複製する（root が要るのはここだけ。`kernel.yama.ptrace_scope=1` のため）。複製した fd が同じバッファかもう一度確かめる
5. ソケットに接続し、相手のプロセスが uid 1000 か `SO_PEERCRED` で確かめてから、fd と小さなヘッダ（本数・サイズ・pid）を渡して終了

**しないこと**
- アイトラッカーを止める・アタッチする・ptrace する・シグナルを送る・メモリ（`/proc/<pid>/mem`）を読み書きする
- ファイルを書く、バッファを自分で読む・mmap する、それ以外の fd を渡す
- 常駐する、サービスになる

`eyecam-rec` 側も、知らない相手（root 以外）からの grab 用接続、uid 1000 以外からの ctl 接続は無視する。
受け取ったバッファは **読み取り専用**（`PROT_READ`）で mmap し、書き込みも `DMA_BUF_IOCTL_SYNC` もしない。
`eye-server.mmap` も読み取り専用で開く（`metadata_requested` などは一切書かない）。常駐モードでも root にはならない。

注意: sudo で入れる元の `eyecam-grab` は steamos が書き換えられる場所にある（`~/.local/lib/eyecam` や `target/release`）。
sudo で動かすのは、自分でビルドしたもの、またはリリースのものを中身を確認したうえで。install_grab.sh は入れる前に sha256 を出すので、
自分でビルドしたなら `sha256sum target/release/eyecam-grab` をビルド直後に控えておいて比べる。

`eyecam-rec` が grab からの接続を受けるのは、root か自分で起動した子プロセス（`SO_PEERCRED` の pid）からだけ。ただし逆向き
（eyecam-grab が渡す相手）は uid しか確かめないので、同じユーザーのほかのプログラムが先にソケットを作れば受け取れる。

## しくみのメモ

- 目のカメラは V4L2 デバイスではなく、XRService が eyetracking に渡す udmabuf の中を通る。1 フレームは 512 バイト行 × 400 行で、
  実際の画は 400 列（400..511 列はパディングで 0）。スロット 0–3 が片目、4–7 がもう片目で、各スロットは「64 バイトのヘッダ + フレーム」、
  同じ目の中のスロット間隔は 262208 バイト（256 KiB + 64）。**2 つ目の目のグループは、その間隔から予想される位置より 64 バイト後ろから始まる**
  （別々に確保されているらしい。初めての実機録画で判明）
- リングの位置は毎回変わるので探す。探し方は FrameEyeCameraFeed の `framestream.c`（MIT、Curtis English。`NOTICE` 参照）の移植で、
  20% 以上が明るい・1 秒間更新が続く、の 2 条件がそろったときだけロックする（元は装着中も条件だったが、近接センサーが
  かぶっていても低い顔があるので外した）。「更新が続く」は 1 秒に 3 回以上書き換わること（片目 4 スロットなので、1 つのスロットは
  カメラの速さの 4 分の 1 で書き換わる。15 fps のカメラでは毎秒 3.75 回。元の 5 回では 15 fps のカメラでロックできないことがあった）
- 両目のスロットがそろっていても、**それぞれのカメラに 4 スロットずつないリングはロックしない**（`few_slots` のまま探し続ける）。
  HMD を外しているときは、写っていないスロットのところでリングをたどるのが止まり、5 スロット（右目 1・左目 4）や 6 スロットで
  ロックしていた。右目は 4 枚に 1 枚しか読めず 22.5 fps のまま校正や録画が通ってしまう（2026-10-16〜25 の 138 回中 17 回。
  どれも外しているか、かぶったその秒）。アドレスの区切りがない部分的なリングは片方のカメラだけなので、絵が違って見えても両目には
  分けない（左目のカメラの 4 スロットを絵で 2 つに分けて、右目に左目の映像を送っていた）。
  念のため、ロックしたあと片方のカメラの枚数がもう片方の半分未満（少しは来ている）の状態が 5 秒続いたら、探し直す
  （ログ `one eye camera's frames came far slower …`。録画・校正中なら meta.txt に `unbalanced_at_t_raw`）。
  片方のカメラが止まったときはこれに当たらず、今までどおりもう片方で続ける。探し直して同じスロットのリングが見つかり、
  またそうなったら、そのリングではもう探し直さない（ログに 1 回だけ `on the same slots as before: kept`。本当に片方のカメラが
  遅い HMD で、ロックと探し直しを繰り返さないため。待機中と録画・校正中でそれぞれ、最後の 8 つのリングを覚えておく）
- 正確な先頭位置は eyecam 独自で、**スロットごと**に決める: ピクセルは黒くても 0 にならず（黒レベル約 4）毎フレーム変わる一方、
  パディング列と行間のすき間は 0 のまま変わらない。その境目がぴったり合う位置を先頭にする（パディング削除がずれない／ヘッダが先頭の直前に来る）
- ヘッダの先頭 8 バイトはカメラのタイムスタンプ（u64、CLOCK_MONOTONIC_RAW の ns。90 fps で 11.11 ms 間隔）。残り 56 バイトは今のところ 0。
  ライブ処理のカメラの速さ（上）と status.json の `cam_fps` はこの時刻から測る
- カメラは CPU キャッシュを通さずに書くので、読む直前にその範囲だけ `dc civac`（clean + invalidate）してから読む。
  `framestream.c` と同じやり方。clean が先なので誰かの書き込みを消すことはなく、データも変えない
- 新しいフレームは、スロットのサンプル指紋か 64 バイトヘッダが変わったことで検出し、1 ポーリング（2.5 ms）変化が止まってからコピー、
  コピー中に変わっていたら捨ててやり直す（書きかけのフレームを録らないため）

## まだ確かめていないこと

- （確認済み）スロットごとの枠合わせは、9f033c2 以降の実機の 5 セッションすべてで `framing_shift=[0, 0, 0, 0, 64, 64, 64, 64]` になった
- メモリ上の並びでの L/R の判定を、実機のロックで動かすこと（判定のしかたは 6 セッションの記録と合成テストで確認済み）
- 常駐モードで実際にバッファを受け取ってからの動き（idle → searching → recording、HMD を外したときの `locked=false`、
  トラッカー再起動で waiting_fds に戻る）。受け取る前の waiting_fds と、`--fake` での状態遷移・返事・更新頻度は確認済み
- 広げた探索（枠の外の瞳）を、寝転んでライブで使うこと。確かめたのは録画の流し直しだけ（上の「枠の外の瞳」）。ライブでは Valve の開き具合は
  frameeyeosc が要求しているあいだしか届かないので、届かないときは前の瞳の近さで確かめる方になる（録画ではそちらを確かめていない）
- ライブ処理を実機のバッファで動かすこと（共有メモリへの書き込み、`calib wear` / `calib user`、CPU）。同じ処理スレッドに録画済みの
  フレームを流すテスト（`livesvc::tests::worker_on_a_session`）では、かぶり校正・共有メモリ・終了時の後始末まで確認済み
