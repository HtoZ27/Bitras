# دليل المستخدم النهائي: bitras-iced مع iced 0.14

> **مُستبدَل (2026-12-15):** هذا الدليل يوثّق جسر iced 0.14 (vendoring + `[patch.crates-io]`) الذي أزالته هجرة 0.15؛ يبقى سجلًا تاريخيًا. الدليل الحالي: [`iced-0.15-guide.md`](iced-0.15-guide.md).

هذا الدليل يشرح كيف تضبط تطبيق **iced 0.14** ليرسم بمحرك bitras (الحزم
`bitras-iced` + `bitras-core` + الـbackends)، وما الذي تتوقعه بالضبط من كل
backend، وكيف تشخّص المشاكل الشائعة. يصف الحالة الحالية (bitras 0.3.3) كما هي
في الكود؛ كل حدّ مذكور هنا موجود في الكود أو في `README.md` الجذري.

## لماذا يوجد خطوة ضبط أصلاً؟ (الضرورة باختصار)

- iced **0.14** المستقر يثبّت `cosmic-text 0.15` في حزم الرسوميات الخاصة به.
- bitras يستخدم `cosmic-text 0.19` مباشرةً (نسخة مُستورَدة محلياً في
  `third_party/cosmic-text` لأن 0.19 لم يُصدر بعدُ إلى crates.io).
- لتوحيد النسختين في نسخة واحدة (0.19) يلزم استيراد ثلاث حزم من iced وتعديل
  مرجع cosmic فيها إلى 0.19 بالمسار، ثم ربطها بقسم `[patch.crates-io]` في
  **جذر الـworkspace الخاص بك**. التفاصيل والأوامر القابلة لإعادة التنفيذ في
  `docs/cosmic-text-unification.md`.
- هذا جسر مؤقت: خط تطوير iced (0.15-dev) يستخدم أحدث خط cosmic أصلاً، فعند
  تبنّي إصدار 0.15 النهائي تُحذف النسخ المستورَدة والـpatch كلها (ويرتفع حدّ
  Rust الأدنى المطلوب إلى 1.93 وقتها). حتى ذلك الحين، الخطوة التالية إلزامية.

## 1) المتطلبات

- Rust حديث: `rust-version = 1.90` في كل حزم bitras.
- نسخة محلية من مستودع bitras (حالياً لا نشر على crates.io؛ الاعتماد بالمسار):

  ```sh
  git clone <رابط-مستودع-bitras> bitras
  ```

  الترتيب المقترح في هذا الدليل أن يكون مجلد `bitras/` أخاً لمجلد تطبيقك:

  ```
  my-app/
  +-- Cargo.toml
  +-- src/main.rs
  bitras/
  +-- third_party/ ...   <- لا تعدّل هنا شيئاً
  ```
- على دبيان/أوبونتو، تبعيات النظام اللازمة لبناء الاختبارات والخطوط (كما في CI):

  ```sh
  sudo apt-get install -y libfontconfig-dev libfreetype6-dev
  ```
- نافذة حقيقية تحتاج جلسة رسوميات (X11 أو Wayland). الـbackend الافتراضي
  (software) لا يحتاج GPU إطلاقاً، لكن النافذة نفسها تمر عبر سياق العرض.

## 2) الإعداد (ثلاث خطوات)

في `Cargo.toml` تطبيقك أضف:

```toml
[package]
name = "my-app"
version = "0.1.0"
edition = "2021"

[dependencies]
iced = "0.14"
# الـbackend الافتراضي: software (بلا أي تبعية GPU).
bitras-iced = { path = "../bitras/integration/iced" }
# لبناء GPU أضف الميزات، مثالاً:
# bitras-iced = { path = "../bitras/integration/iced", features = ["opengl"] }

# توحيد cosmic-text على 0.19 -- يجب أن يكون الـpatch في جذر الـworkspace
# (Cargo.toml الأعلى) وبالضبط بهذه المسارات نسبةً إلى جذرك:
[patch.crates-io]
iced_graphics = { path = "../bitras/third_party/iced_graphics" }
iced_tiny_skia = { path = "../bitras/third_party/iced_tiny_skia" }
cryoglyph = { path = "../bitras/third_party/cryoglyph" }
```

ملاحظات لا تُختصر:

- الـpatch محلي بجذر workspaceك فقط؛ وجوده في `Cargo.toml` حزمة فرعية لا أثر له.
- أبقِ المداخل الثلاثة كلها رغم أن التحذير `patch ... was not used` قد يظهر
  لـ`cryoglyph` و`iced_tiny_skia` بالميزات الافتراضية: الحافتان خاملتان افتراضياً،
  وحذف `cryoglyph` وحده يكفي لإبقاء `cosmic-text 0.15` في القفل عبر
  `iced_wgpu` حتى لو لم يُبْنَ شيء منها (موثق في مستند التوحيد).
- تحقق أن التوحيد حصل قبل أي شيء آخر:

  ```sh
  cargo tree -i cosmic-text@0.15.0
  # المتوقع: error: package ID specification `cosmic-text@0.15.0` did not match any packages
  cargo tree -i cosmic-text
  # المتوقع: cosmic-text v0.19.0 واحد فقط (source: مسار .../bitras/third_party/cosmic-text)
  ```

## 3) مثال كامل (عدّاد) -- مجرّب كما هو

```rust
use bitras_iced::BitrasRenderer;
use iced::widget::{button, column, text};
use iced::Element;

#[derive(Default)]
struct Counter(u64);

#[derive(Debug, Clone)]
enum Message {
    Increment,
}

fn update(counter: &mut Counter, message: Message) {
    match message {
        Message::Increment => counter.0 += 1,
    }
}

fn view(counter: &Counter) -> Element<'_, Message, iced::Theme, BitrasRenderer> {
    column![text(counter.0), button("+").on_press(Message::Increment)].into()
}

fn main() -> iced::Result {
    iced::run::<Counter, Message, iced::Theme, BitrasRenderer>(update, view)
}
```

الفكرة الوحيدة الجديدة مقارنة بتطبيق iced العادي: المعامل الرابع
`BitrasRenderer` هو الذي يربط التطبيق بمُركّب bitras (نوع `Compositor`
المربوط به هو `BitrasCompositor`). بقية كودك -- الودجتات والأحداث والثيمات --
يتصرف كالمعتاد.

التشغيل والتحقق:

```sh
cargo run                      # تفتح نافذة العدّاد
cargo run 2>bitras.log         # شاهد سطر اختيار الـbackend في stderr
grep '^\[bitras\] backend:' bitras.log
# المتوقع شيئاً مثل: [bitras] backend: software (auto: true)
```

## 3.5) كيف يرتبط bitras بـiced (المعمارية)

bitras لا يفرض إطاراً جديداً على تطبيقك؛ هو يركّب نفسه على واجهتَي iced 0.14
القياسيتين: **الـRenderer** (يرسم الودجتات) و**الـCompositor** (يملك النافذة
والعرض). النقطة الوحيدة التي تلمسها في كودك هي اختيار النوع
`BitrasRenderer` كما في المثال أعلاه. بقية الربط داخلي في حزمة `bitras-iced`:

```
تطبيقك: update(...) / view(...) -> Element<..., BitrasRenderer>
        |
        v
iced::run / iced_winit (حلقة الأحداث والنوافذ من iced نفسها)
        |
        +-- BitrasRenderer ----------------+
        |   iced_core::Renderer            |  يكتب في مشهد bitras
        |   iced_text::Renderer            |  (bitras_core::scene::Scene)
        |   iced_graphics::text::Renderer  |  المحفوظ داخل الـrenderer
        |   geometry::Renderer (Canvas)    |
        |
        +-- BitrasCompositor (iced_graphics::compositor::Compositor)
                |  مربوط بالـRenderer عبر compositor::Default
                v
        present(): render_graph::build(scene)
                   -> Vec<RenderCommand> -> backend.execute(...)
                   -> نسخ softbuffer أو عرض EGL/WSI أصلي
```

الخرائط الدقيقة بين الواجهتين (كلها في `integration/iced/src/`):

| من iced | في bitras | ماذا يحدث |
|---|---|---|
| `iced_core::Renderer::fill_quad` | `renderer.rs:313` | الرباعي (ألوان/حواف مستديرة) يتحول إلى عقدة `Scene` |
| `iced_text::Renderer::{fill_paragraph, fill_editor, fill_text}` | `renderer.rs:420,488,611` | النص يُشكَّل بـFontSystem cosmic-text 0.19 الوحيد المشترك (حزمة `bitras-fonts`) ثم عقد نصية |
| `iced_graphics::text::Renderer::fill_raw` | `renderer.rs:674` | النص الخام من كاشات iced_graphics (المصحَّحة إلى 0.19 بالـpatch) |
| ودجت `canvas` (`geometry::Renderer`) | `geometry.rs:646` + `Frame` في `:408` | مسارات `Path/Fill/Stroke` تتحول إلى عقد عبر `fill_to_node`/`stroke_to_node`؛ الـFrame يدير transform/clip stack |
| ودجت `image`/`svg` | `image_render.rs` / `svg.rs` | فكّ الترميز ثم تسجيل البكسلات في مخزن الصور العالمي، وعقد رسم مطابقة |
| `Compositor::with_backend` | `compositor.rs:328` | يبني صندوق الـbackend المختار (القسم 4) ويعيد `BitrasCompositor` |
| `create_renderer` / `create_surface` / `configure_surface` | `compositor.rs:553,557,630` | يصنع `BitrasRenderer` وسطح `BitrasSurface` (مقبض softbuffer + EGL/WSI عند التوفر) |
| `present(renderer, surface, viewport, background)` | `compositor.rs:654` | انظر التسلسل أدناه |
| `information()` | `compositor.rs:643` | اسم الـadapter المعروض في سجلات iced التشخيصية |

تسلسل كل إطار داخل `present` بالترتيب:

1. `render_graph::build(&renderer.scene)` يحوّل مشهد bitras إلى تيار
   `RenderCommand` واحد (نفس التيار الذي يفهمه كل backend).
2. `scale_commands(..., viewport.scale_factor())`: المشهد منطقي والعرض فيزيائي،
   فالمقياس يُطبَّق مرة واحدة هنا (وهذا ما يجعل HiDPI مملوءاً لا ربعاً علوياً).
3. لون الخلفية (إن كان غير شفاف) يُدرج كأول أمر؛ ثم يُتخطّى الرسم إن كان
   التيار مطابقاً تماماً للإطار السابق (تتبع ضرر)، أو يُقصّ الرسم إلى مستطيل
   الضرر الجزئي عند الـbackends الداعمة.
4. `backend.begin_frame*()` <- `backend.execute(&commands)` <- `backend.end_frame()`
   عبر واجهة `bitras_core::BackendSurface` (صندوق: `Box<dyn BackendSurface>`).
5. العرض للنافذة: نسخ إلى سطح softbuffer في software/Vulkan/WebGPU، وعبر سطح
   نافذة EGL في OpenGL عند توفره (وإلا نسخ أيضاً)، وWSI في Vulkan للسطح الأول
   المُلحق فقط.

طبقة التحويل بين النوعين (`conversions.rs` + دوال `to_bitras_rect`/`to_iced_rect`
في `geometry.rs`) هي كل ما يترجمه تطبيقك ضمنياً: مستطيلات ونقاط وألوان iced
تصبح مقابلاتها في `bitras-core`، والعكس عند APIs العامة مثل
`bitras_color_to_iced`.

أخيراً، عقد الخيوط: `BitrasRenderer` من نوع `Send` (يجوز نقله بين خيوط iced)،
أما `BitrasCompositor` فليس `Send` (يملك سياق softbuffer) ويجب أن يبقى على
خيط النافذة -- وهو موقع iced الطبيعي له أصلاً، فلا يحتاج تطبيقك أي إجراء.

### مثال واقعي مثبت: ربط تطبيق كامل (تطبيق مضيف)

> الأسماء والمسارات أدناه مثال محايد (host-app) وليست إشارة إلى مشروع بعينه.

الأنماط التالية مأخوذة من تطبيق حقيقي يشغّل bitras-iced على iced 0.14 في
الإنتاج (`crates/host-app/` في workspace المستهلك الخاص به) -- وهي التكملة
العملية لما سبق:

**1) اسم مستعار واحد للـrenderer في كل التطبيق.** لا تكتب `BitrasRenderer`
في توقيعات الـviews؛ عرّفه مرة واحدة ثم استخدم الاسم المستعار في كل مكان،
فيصبح تبديل الـrenderer سطراً واحداً (وحتى مقارنة A/B مع renderer iced
الأصلي ممكنة):

```rust
// crates/host-app/src/renderer.rs
#[cfg(feature = "tiny-skia-reference")]
pub type OskRenderer = iced::Renderer;

#[cfg(not(feature = "tiny-skia-reference"))]
pub type OskRenderer = bitras_iced::BitrasRenderer;
```

ثم توقيعاتك كلها `Element<'_, Message, iced::Theme, crate::renderer::OskRenderer>`
ونقطة الدخول بالـturbofish الكامل والباني القياسي:

```rust
// X11 (وXWayland): crates/host-app/src/backend/x11.rs
let _ = iced::application::<KeyboardApp, Message, iced::Theme, crate::renderer::OskRenderer>(boot, update, view)
    .title(title)
    .theme(theme)
    .subscription(subscription)
    .window(window_settings())
    .resizable(true)
    .style(app_style)
    .font(NOTO_ARABIC)
    .font(NOTO_NASKH)
    .run();
```

**2) الربط لا يتغير بتغيّر بروتوكول العرض.** نفس الـturbofish يعمل على
Wayland layer-shell عبر `iced_layershell::application::<..., OskRenderer>(boot, namespace, update, view)`
مع `LayerShellSettings` خاصة بالسطح (`backend/wayland.rs:79`) -- لأن الربط
على مستوى Renderer/Compositor، لا يعرف شيئاً عن X11 مقابل Wayland.

**3) مرّر features الـbackend عبر features تطبيقك، واجعل bitras-iced اختيارياً:**

```toml
# crates/host-app/Cargo.toml
[features]
opengl = ["bitras-iced/opengl"]   # G1: backend OpenGL الحقيقي
vulkan = ["bitras-iced/vulkan"]   # V1: backend Vulkan
x11 = ["x11rb", "bitras-iced", ...] # التبعية نفسها تُفعَّل عبر ميزة العرض

[dependencies]
iced = { version = "0.14", default-features = false, features = ["tokio", "x11", "wayland", ...] }
bitras-iced = { path = "../../vendor/bitras/integration/iced", optional = true }
```

لاحظ أيضاً: بُني `iced` بلا ميزاته الافتراضية مع قائمة ميزات صريحة -- يمكنك
تقليص بصمة تطبيقك كذلك، والاحتفاظ بميزة `tiny-skia` الخاصة بـiced فقط إن
أردت الـrenderer المرجعي للمقارنة.

**4) اختر backend الرسم وقت التشغيل عبر جسر بيئي قبل `.run()`.** طبقة نوافذ
iced تنشئ الـcompositor دائماً بمعامل `backend = None`، فيصل اختيار bitras
عبر `BITRAS_BACKEND` الذي يقرأه `with_backend` -- والتطبيق يضبطه **قبل**
إطلاق النافذة من إعداداته المحفوظة، مع حماية بـ`cfg(feature)` كي يبقى الطلب
غير المُجمَّع على software بصوت عالٍ بدل خطأ (المنطق الكامل في
`crates/host-app/src/main.rs:308-352`، والتعليق التوضيحي في `:486-490`):

```rust
match settings.render_backend {
    #[cfg(feature = "opengl")]
    RenderBackend::OpenGl => std::env::set_var("BITRAS_BACKEND", "opengl"),
    #[cfg(feature = "vulkan")]
    RenderBackend::Vulkan => std::env::set_var("BITRAS_BACKEND", "vulkan"),
    _ => std::env::set_var("BITRAS_BACKEND", "software"),
}
// ثم فقط: backend::x11::run() / wayland::run() التي تستدعي .run()
```

**5) حمّل الخطوط المخصصة قبل أول إطار، وسخّن صندوق الخطوط بالخلفية.** أول إنشاء
نافذة يدفع كلفة تهيئة صندوق الخطوط المشترك مرة واحدة (فهرسة خطوط النظام)؛
التطبيق يدفع الخطوط المضمّنة أولاً ثم يشغّل التسخين في خيط خلفي
(`backend/x11.rs:29-44`):

```rust
#[cfg(not(feature = "tiny-skia-reference"))]
{
    // Result (FontLoadError) so an over-budget/refused face is never silent.
    bitras_iced::font::load_font_data(NOTOSANS_ARABIC_BYTES)
        .expect("bundled Arabic face is within the font budget");
    bitras_iced::font::load_font_data(NOTONASKH_BYTES)
        .expect("bundled Naskh face is within the font budget");
    std::thread::spawn(bitras_iced::font::prewarm); // كلفة لمرة واحدة، خارج المسار الحرج
}
```

**6) تخطيط الـworkspace المستهلِك.** الـworkspace الخاص بالمستهلك يستثني
نسخة bitras المُستورَدة من أعضائه (`exclude = ["vendor/bitras", ...]`) لتحفظ
استقلالية حلّ تبعياتها، ويضع الـ`[patch.crates-io]` في جذره لمجلداته
المستورَدة الخاصة (بما فيها `iced_winit` و`softbuffer` المعدّلتان لأغراضه هو
-- هذه إضافات خاصة به، لا تخص bitras). المبدأ العام القابل للنقل: **الـpatch
دائماً في جذر المستهلك، والنسخ المستورَدة خارج الأعضاء**.

**7) خطافات لقطة الشاشة قابلة للضبط من التطبيق.** الـcompositor يقرأ
`BITRAS_SCREENSHOT` (مسار PNG) و`BITRAS_FRAMES` (عدد الإطارات ثم خروج) من
البيئة عند الإنشاء؛ التطبيق الجدّي يحوّل وسائط سطر أوامره إليهما قبل
التشغيل كما في `main.rs:391,409` لالتقاط بكسل حقيقي بلا نافذة تفاعلية.

## 4) الـbackends الافتراضية: ماذا تبني وماذا سيُختار

في `bitras-iced` عليك تفعيل **backend واحد على الأقل** بمفتاح ميزة، وإلا يفشل
البناء برسالة `compile_error!` صريحة. المفاتيح:

| المفتاح | ماذا يشغّل | ملاحظة |
|---|---|---|
| `software` (افتراضي) | راستر CPU عبر tiny-skia | صفر تبعيات نظام وقت البناء؛ الأبطأ على المشاهد الثقيلة |
| `opengl` | رسم GL 3.3 عبر EGL (تحميل `libEGL` وقت التشغيل) | العرض الأصلي عبر EGL على X11/Wayland |
| `vulkan` | مركّب Vulkan (ash) | العرض الأصلي بـWSI يُفعَّل للسطح الأول فقط |
| `webgpu` | مركّب WebGPU عبر wgpu 31 | تهيئة الجهاز تُحجب عند إنشاء الـcompositor |

يمكن تفعيل عدة مفاتيح معاً. عند غياب طلب صريح يختار الـcompositor تلقائياً
بهذا الترتيب: OpenGL ثم Vulkan، بشرط وجود متغير عرض (`DISPLAY` أو
`WAYLAND_DISPLAY`)؛ وإن فشلت تهيئة المختار سقط إلى software مع سطر تفسيري.

### اختيار وقت التشغيل

عبر المتغير `BITRAS_BACKEND` (أولوية للمعامل الصريح من التطبيق إن وُجد، وإلا
المتغير، وإلا auto):

```sh
BITRAS_BACKEND=software cargo run   # دائماً CPU
BITRAS_BACKEND=opengl   cargo run   # يفشل صراحةً إن لم يُبنَ بمفتاح opengl
BITRAS_BACKEND=vulkan   cargo run
BITRAS_BACKEND=webgpu   cargo run
BITRAS_BACKEND=auto     cargo run   # = الفارغ = غير المضبوط
```

تنبيهات سلوكية موثقة في الكود:

- قيمة غير معروفة (غلطة إملائية مثل `vulkann`) **لا** تفشل: يعمل التطبيق بـsoftware
  مع سطر `[bitras] unknown backend ...` في stderr. تحقق دائماً من بنر
  `[bitras] backend:` بعد أي ضبط.
- بلا متغيري عرض (جلسة بلا `DISPLAY`/`WAYLAND_DISPLAY`، غالباً SSH بلا توجيه):
  الـauto يعطي software حتى لو بُنيت الـGPU -- الرسالة تقول "no display server".

## 5) ميزات SVG والرسوم

على الافتراضي تكون `svg-text` و`svg-gradient` و`svg-group-opacity` **مفعّلة**،
فأيقونات SVG بتدرجات ونصوص وشفافية مجموعات تُرسم كما هي. اختيارياً:

- `svg-color-rotation`: يُفعّل تلوين أيقونات SVG الأحادي (`apply_tint`).
- `svg-gzip`: قبول SVG مضغوط `.svgz` (يضيف `flate2`).

لا تبنِ بـ`--no-default-features` إلا لسبب مقصود: بإطفاء الافتراضي تختفي
التدرجات/النصوص/الشفافية من الرسم بصمت، وبإطفاء كل الـbackends يفشل البناء
عمداً (انظر القسم 4).

## 6) الصور والخطوط

- **الصور المدعومة داخل iced:** PNG وJPEG وGIF وBMP فقط (فكّ من حيث المبدأ عبر
  قارئ خاص في bitras). WebP/AVIF/TIFF لا تُفكّ: العنصر يُرسم فارغاً مع سطر
  `image decode failed, image dropped` واحد في stderr. GIF وAPNG المتحركة
  تعمل عبر مسار فكّ خلفي محدود بسقف بايتات؛ اتجاه EXIF يُحترم لصور JPEG/PNG.
- **الخطوط:** خطوط النظام تُكتشف وتُستخدم تلقائياً عبر fontconfig/cosmic-text
  بنسخة 0.19 الموحدة. خط مخصص غير مثبت على النظام يحتاج تحميله عبر آليات
  الخط الخاصة بـiced/bitras قبل أول رسم؛ خط فاسد البيانات يُرفض عبر نظام
  ميزانية الخطوط (64MiB للخط/للكل افتراضياً) مع سطر في stderr -- راقبه عند أي
  "نص بخط خاطئ" مفاجئ.

## 7) حدود كل backend (نفس المشهد قد يختلف قليلاً)

من `README.md` الجذري، وهي حدود حقيقية في الكود لا ملاحظات عابرة:

| الـbackend | الحدود المعلنة |
|---|---|
| OpenGL | الزجاج بمنطقة >=4096px يصير طبقة ملوّنة بلا ضبابية؛ التداخل العميق للطبقات ذات التأثيرات الحسابية يُركَّب ضد الشاشة الرئيسية لا الطبقة الأب (F-096) |
| Vulkan | قصّات المسارات المتداخلة حتى 8 مستويات (الأعمق يُتجاهل)؛ عزل الطبقات حتى 4 مستويات (الأعمق يُرسم غير معزول) |
| WebGPU | قصّات حتى 8؛ عزل الطبقات حتى 6 (حوض ديناميكي) |
| software | لا سقف للقصّ ولا للطبقات؛ لكن `DrawCustomShader` (شيدر WGSL مخصص) يُتخطّى بالكامل (يعمل على GPU فقط) |

تحذيرات هذه الحدود تُطبع مرة واحدة لكل عملية عبر `eprintln` -- فإن رأيت
`clip nesting deeper than 8` فالمشهد تغيّر بصمت بعد ذلك السطر.

## 8) استكشاف الأخطاء الشائع

| العرض | السبب الأرجح | الإصلاح |
|---|---|---|
| `cargo tree` يُظهر cosmic-text 0.15 و0.19 معاً | الـpatch غائب أو ليس في جذر الـworkspace الأعلى، أو مساره لا يوجد | راجع القسم 2 حرفياً ثم أعد `cargo update -p cosmic-text` |
| تحذير `patch cryoglyph/iced_tiny_skia was not used` | طبيعي بالميزات الافتراضية (حواف خاملة) | اترك المداخل الثلاثة؛ التوحيد يعمل ما دام `iced_graphics` مُصحّحاً |
| يعمل على software رغم بناء `opengl` | لا `DISPLAY`/`WAYLAND_DISPLAY` في البيئة، أو فشلت تهيئة EGL فسقط تلقائياً | افتح جلسة رسوميات حقيقية واقرأ سطر `[bitras] backend:` وسبب السقوط قبله |
| يفشل بـ"not compiled in" مع `BITRAS_BACKEND=opengl` | بُني بلا مفتاح `opengl` | أضفه إلى `features` في التبعية (القسم 4) |
| التطبيق يعمل رغم `BITRAS_BACKEND=vulkann` | قيمة مجهولة تسقط إلى software بصمت | تحقق من الإملاء ومن بنر الـbackend |
| صورة فارغة في الواجهة | صيغة غير مدعومة (WebP/AVIF/...) أو بيانات تالفة | حوّل إلى PNG/JPEG/GIF/BMP وراقب stderr |
| لقطة `screenshot` ترجع بايتات فارغة | بُني بلا `software` فلا مسار CPU لترميز PNG في الـrenderer | ابنِ بـ`software`، أو استخدم مسار لقطة الـcompositor |
| نص يختفي/يتبدل خطه صامتاً | خط غير مثبت، أو رُفض بحدود ميزانية الخطوط | ثبّت الخط على النظام وراقب سطور `[font] rejected` |
| بنر `[bitras] backend:` لا يظهر | يُطبع مرة واحدة عند إنشاء الـcompositor؛ ابحث في كامل stderr منذ البدء | جمّع stderr من أول سطر (`2>bitras.log`) |

## 9) التحقق السريع بعد أي ضبط

```sh
cargo tree -i cosmic-text@0.15.0   # يجب ألا يطابق شيئاً
grep -c 'name = "cosmic-text"' Cargo.lock   # المتوقع: 1
cargo check                        # بلا أخطاء
cargo run 2>&1 | grep '^\[bitras\] backend:'
```

## 10) ماذا بعد iced 0.15

عند صدور iced 0.15 وتبنّيه: احذف مجلدات `vendor/`/`third_party/` المستورَدة
وقسم الـpatch بالكامل، ودَع التبعية من crates.io توحّد الخط بنفسها -- وستحتاج
حينها Rust >= 1.93. حتى ذلك الحين، ما في هذا الدليل هو الطريق المدعوم الوحيد.
