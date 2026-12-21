# سجل عيوب Bitras وخطة الإصلاح

> **حالة السجل:** مفتوح -- يُحدَّث مع كل إصلاح.
> **حالة التنفيذ:** المرحلة 0 (P0) مكتملة ومُلتزمة: B-001..B-005، B-007، B-010، B-011، B-017. المرحلة 1: B-006/B-008/B-009/B-012/B-013/B-014/B-015 مغلقة. المرحلة 2: B-016 مغلق (F-179) وB-019 أُزيل ادعاؤه (F-180) وقياسات الأداء منشورة (F-181) وتوثيق Lottie الموسّع منشور (F-182) وبقايا تقييم 2026-12-14 خارج الجدول مغلقة (F-187..F-191)، وتنقية خصوصية المستهلك مكتملة (F-192/F-193)؛ تحسينات الإتاحة قيد الانتظار.
> **اللقطة:** `HEAD = آخر التزام على main`، الإصدار `v0.3.3` + تغييرات API غير منشورة (تحقق شامل: 2026-12-14).
> **النطاق:** محرك عرض لتطبيقات سطح المكتب (Linux أولًا)، وليس محرك ألعاب.
> **قاعدة الانتظار:** لا يُعلَن "نظيفًا" حتى تُغلق كل بنود P0/P1 المؤثرة على المستخدم، وتُثبت البوابات أدناه.
> **حالة التحقق:** أُعيد فحص البنود العشرين مقابل الشيفرة الحالية؛ نتيجة كل بند في sec.8.

---

## 0) تعريف "نظيف بدون عيوب"

يُعد المشروع نظيفًا عندما تتحقق كل النقاط التالية:

- [x] لا يوجد عيب P0 أو P1 مفتوح في هذا الملف -- كل بنود P0/P1 في الجدول أدناه مغلقة؛ المتبقي مؤجل خارج P0/P1 (B-018 منصات، B-020 إتاحة).
- [x] `cargo test --workspace` أخضر، مع تشغيل اختبارات الـ GPU الحقيقية (لا SKIP) -- بوابتان صارمتان محليًا وعلى X الحيّ، وأصبحت CI حاجزة (F-171).
- [x] `cargo clippy --workspace --all-targets -- -D warnings` و`cargo fmt --all -- --check` أخضران (F-168/F-171).
- [x] التغليف -- **بديل `cargo package --workspace` بقرار B-008 (داخلي فقط):** الحزم الخالية من الـpatch (`bitras-core`، `bitras-animation`، `bitras-layer-shell`، `bitras-tray`) تُحزم وتُتحقق بالكامل؛ `bitras-fonts` وما فوقها `publish = false` (F-176).
- [x] مثال iced كامل يعمل من README، ويُختبر في CI -- `integration/iced/examples/iced_app.rs` + دليل `docs/iced-0.15-guide.md` + مهمة `iced-example` في CI (F-177).
- [x] README وPROJECT_CONTEXT يطابقان الشيفرة (لا ادعاءات غير منفذة) -- B-011/F-167 + دليل iced 0.14.
- [x] المشروعان المستخدِمان (المستهلك الأول والمستهلك الثاني) يُعاد تجديد نسختهما المضمّنة (vendor) ويجتازان بواباتهما -- جُدّدا إلى bitras 0.3.3/iced 0.15-dev (المستهلك الأول: `e161647`؛ المستهلك الثاني: لقطة `dfe8042`)؛ مزامنة إصلاح F-183 في نسختيهما تتم عند vendor sync التالية.

---

## 1) ملاحظات من الاستخدام الحقيقي

المحرك مستخدم فعليًا في مشروعين، وهذا يغيّر ترتيب الأولويات:

| المشروع | كيف يستخدم Bitras | ما يختبره فعليًا | ما لا يختبره |
|---|---|---|---|
| المستهلك الأول (host app) | `vendor/bitras`، iced 0.14، `BitrasRenderer`، برمجي/OpenGL/Vulkan، خطوط Noto Arabic/Naskh مضمّنة | النص العربي RTL، الكاش، اللقطات، تبديل الـ backend عبر `BITRAS_BACKEND`، EGL/Vulkan present | SVG من ملف، EXIF، WebP/AVIF، خطوط >16MiB |
| المستهلك الثاني | `bitras/` مضمّن، iced 0.14، أيقونات SVG من الذاكرة | `BitrasRenderer`، SVG من الذاكرة، الواجهات | SVG من ملف، صور فوتوغرافية، تكامل GPU الكامل |

**استنتاجات:**
1. المستهلك الأول يضبط `BITRAS_BACKEND` صراحةً في `main.rs`، لذلك يعمل GPU لديه رغم أن README لا يوثّق المتغير. العيب يظهر للمستخدم الجديد، لا للمشروع الحالي.
2. `DECISIONS.md:255` يقرّر رفض `svg::Data::Path` كسياسة أمنية (لا قراءة ملفات من handle). هذا قرار مقصود، لكنه يكسر واجهة iced القياسية `Svg::from_path`؛ يجب إمّا مراجعته أو توثيقه بوضوح مع بديل.
3. **تصحيح دقيق بخصوص الخطوط:** cosmic-text/fontdb يحمّل خطوط النظام بلا سقف 16MiB (`fonts/src/lib.rs:76-83`)، لذلك أي خط مثبّت على النظام (Noto CJK مثلًا) يعمل. السقف في Bitras يقع فقط على الخطوط **المضمّنة** التي تمر عبر `load_font_data` أو `iced .font(...)`، وهو سقف **تراكمي لعمر العملية** لأن الطابور لا يُفرَّغ (`fonts/src/load.rs:56-59`). خطوط المستهلك الأول صغيرة (244KB و176KB) فلا تتأثر، والمستهلك الثاني لا يضمّن خطوطًا. لكن تطبيقًا يضمّن Noto Sans CJK (18.6MB) أو Noto Serif CJK (25-26MB) سيرفضه المحرك بصمت، ويظهر tofu فقط إذا لم يكن على النظام خط بديل.
4. المشروعان لا يستخدمان صور الهاتف أو WebP، لذلك عيوب الصور لا تظهر فيهما -- لكنها تظهر في أي تطبيق آخر.

---

## 2) جدول العيوب

| ID | الأولوية | المجال | العيب | الدليل | الحالة |
|---|---|---|---|---|---|
| B-001 | P0 | Backend | بناء GPU لا يختار GPU تلقائيًا: التشغيل يبقى Software ما لم يُضبط `BITRAS_BACKEND` غير الموثّق، بلا سطر إقلاع | `iced_graphics-0.14.0/src/compositor.rs:21-27`؛ `integration/iced/src/compositor.rs:353-359, 449-453`؛ `README.md:47-49` | مغلق -- F-163a |
| B-002 | P0 | SVG | `Svg::from_path` يعيد 100x100 فارغًا | `integration/iced/src/svg.rs:114-117, 157-166`؛ `DECISIONS.md:255` | مغلق -- F-163b |
| B-003 | P0 | الصور | EXIF Orientation مُتجاهل: صور الهاتف مدوّرة | `integration/iced/src/image_render.rs:508-565` | مغلق -- F-163c |
| B-004 | P0 | الأمان | GIF/APNG بلا ميزانية بايتات: حتى ~4GiB لصورة واحدة | `image_render.rs:19, 68, 281, 290, 468, 477` | مغلق -- F-163d |
| B-005 | P2 (P1 مشروط) | الخطوط | سقف تراكمي 16MiB/64 خطًا للخطوط **المضمّنة** فقط يُسقطها بصمت؛ خطوط النظام غير متأثرة | `fonts/src/load.rs:10-11, 36-52, 56-59`؛ `fonts/src/lib.rs:76-103`؛ `integration/iced/src/compositor.rs:575-576` | مغلق -- F-165 |
| B-006 | P1 | الصور | PNG/JPEG/GIF/BMP فقط، وسقف 16MP/32MiB يرفض صورًا عادية | `image_render.rs:18-19, 302-317, 735-738` | مغلق -- F-175 |
| B-007 | P2 | SVG | مستند أكبر من 1MiB لا يُكاش إطلاقًا (حد الكاش 1MiB والمحلل 4MiB)، فيُعاد تحليله عند كل قياس/رسم، وكل تحليل يفتح خيطًا 64MiB وينتظره | `integration/iced/src/svg.rs:15, 47-50, 157-166, 194-199`؛ `core/src/svg/mod.rs:524-534, 737` | مغلق -- F-166 |
| B-008 | P1 | التوزيع | حزم المسار بلا `version` تمنع `cargo package` للـ backends/fonts/iced (أما `bitras-core` وحدها فتُحزم بنجاح)؛ لا نشر على crates.io | `backends/software/Cargo.toml:18-28`؛ `fonts/Cargo.toml:6,16`؛ `Cargo.toml:35-38` | مغلق -- F-170/F-176 (داخلي فقط؛ الحزم الخالية من patch فقط تُحزم) |
| B-009 | P1 | CI | GPU غير حاجز، وanimation/Lottie غير مختبَرين، وCI مزدوج | `.github/workflows/ci.yml:26,45,56`؛ `gates.yml:17,28` | مغلق -- F-171 |
| B-010 | P1 | اللقطات | `screenshot` تعيد `Vec` فارغًا على OpenGL فقط؛ Vulkan/WebGPU لهما مسار offscreen. ومسار `Renderer::screenshot` يتطلب feature `software` | `integration/iced/src/compositor.rs:994-1052`؛ `backends/opengl/src/lib.rs:4480-4484`؛ `backends/vulkan/src/lib.rs:1159-1166`؛ `backends/webgpu/src/lib.rs:396-403`؛ `integration/iced/src/renderer.rs:720-765` | مغلق -- F-164 |
| B-011 | P2 | التوثيق | README/PROJECT_CONTEXT يناقضان الشيفرة: SVG extras "opt-in" وهي افتراضية، skeletons، no CI، وBlendMode قديم | `README.md:53-54`؛ `core/Cargo.toml:21`؛ `integration/iced/Cargo.toml:11`؛ `PROJECT_CONTEXT.md:35-36,57-58,61`؛ `core/src/svg/mod.rs:506`؛ `core/src/scene.rs:878-884` | مغلق -- F-167 |
| B-012 | P2 | API | `bitras_core::api` لا يصدّر عقد البناء (RectNode/TextNode/Fill/BlendMode...) | `core/src/api.rs:8-15` | مغلق -- F-172 |
| B-013 | P2 | الحالة العامة | مخزن صور عالمي 256/256MiB بلا عزل ولا `clear()`، و`#[must_use]` على `ShelfPacker` بدل `register_image` | `core/src/image_store.rs:16-20, 93, 120-122, 233-257, 379` | مغلق -- F-173 |
| B-014 | P2 | الأداء | كاشات "امسح الكل" عند 128/256 مدخلًا | `image_render.rs:710-716`؛ `fonts/src/colr.rs:61-64` | مغلق -- F-174 |
| B-015 | P2 | التبنّي | لا مثال iced كامل ولا دليل تركيب/هجرة | `README.md`؛ `integration/iced/examples/` | مغلق -- F-177 |
| B-016 | P2 | animation | إصدار 0.3.0، وLottie مجموعة فرعية موثّقة داخل الـ crate فقط (غائبة عن README)، وبلا CI | `animation/Cargo.toml:3`؛ `integration/lottie-bitras/src/lib.rs:1-40` | مغلق -- F-179 (الإصدار وُحّد في F-170) |
| B-017 | P3 | النظافة | `cargo fmt --check` يفشل (1883 hunk في 115 ملفًا)، وCI لا يفحصه | `animation/src/animation.rs:140,301` | مغلق -- F-168 |
| B-018 | مؤجل | المنصات | Windows/macOS غير مختبرتين/غير مدعومتين رسميًا؛ WSI الـ GPU على X11/Wayland فقط؛ wasm مرفوض | `core/src/backend.rs:128-133`؛ `backends/vulkan/src/context.rs:116-127`؛ `integration/iced/src/compositor.rs:105-145` | مؤجل بعد نضوج Linux |
| B-019 | P2 (دعم مؤجل) | WebGPU | ادعاء دعم المتصفح غير صحيح | `backends/webgpu/src/lib.rs:18`؛ `pollster` في `lib.rs:398` | مغلق -- F-180 (أُزيل الادعاء؛ الدعم لاحقًا) |
| B-020 | مؤجل | الإتاحة | لا accesskit/AT-SPI (وiced 0.14 أيضًا) | لا يوجد في الشجرة | مرحلة لاحقة/طبقة التطبيق |

**خارج النطاق حاليًا:** ميزات الألعاب (المحرك، الفيزياء، input loop)، دعم Windows/macOS قبل نضوج Linux، وتكامل WebGPU في المتصفح.

---

## 3) تفاصيل الإصلاح

### B-001 -- اختيار الـ backend والشفافية

**المشكلة:** iced 0.14 يمرّر `None` دائمًا إلى `with_backend`، وBitras يقرأ `BITRAS_BACKEND` فقط ثم يعود إلى Software. README يبيع `--features vulkan` كأنه كافٍ.

**الإصلاح:**
1. توثيق `BITRAS_BACKEND=software|opengl|vulkan|webgpu` في README مع كل أمر.
2. طباعة سطر إقلاع بالـ backend النشط والجهاز.
3. اختبار تكاملي يثبت أن `BITRAS_BACKEND=vulkan` يختار Vulkan (مع mock/CI مناسب).
4. مراجعة إمكانية تجاوز `Compositor::new` لاختيار GPU تلقائيًا عند توفره، مع fallback معلن.

**قبول:** أمر README + المتغير يعطي الـ backend المطلوب، وسطر الإقلاع يثبته.

---

### B-002 -- SVG من مسار ملف

**المشكلة:** `Data::Path(_) => None`، ثم 100x100 وصمت. القرار في `DECISIONS.md:255` يمنع قراءة الملفات من handle لأسباب أمنية.

**الإصلاح (أحد الخيارين، بقرار المالك):**
- **أ)** دعم المسارات مع سقف حجم/امتداد ورفض `..` وsymlink حسب السياسة، وإرجاع خطأ صريح عند الرفض.
- **ب)** الإبقاء على المنع، لكن:
  - توثيق أن `Svg::from_path` غير مدعوم في README؛
  - إضافة مثال `Svg::from_memory(std::fs::read(path))` كبديل رسمي؛
  - جعل `measure_svg`/`draw_svg` يعيدان/يسجلان خطأً واضحًا بدل 100x100 الصامت.

**قبول:** أيقونة من ملف تظهر أو تفشل برسالة واضحة، مع اختبار.

---

### B-003 -- EXIF

**الإصلاح:** إضافة `kamadak-exif` (موجود أصلًا عبر `iced_graphics/image`) وقراءة `Tag::Orientation` لكل من `Handle::Bytes` و`Handle::Path`، ثم تطبيق 1-8 قبل `premultiply_rgba`. اختبار بعينتين (6 و8).

**قبول:** صورة هاتف تظهر بالاتجاه الصحيح في كل الـ backends.

---

### B-004 -- ميزانية ذاكرة الصور المتحركة

**الإصلاح:**
- ميزانية إجمالية للفك (مثلًا 128MiB) تُحسب قبل تخصيص الإطارات.
- رفض `w*h*4*frames` فوق الميزانية برسالة واضحة.
- عدم تخزين 64 إطارًا كاملة المقاس إذا كانت الشاشة المنطقية كبيرة؛ تحجيم أو إسقاط.
- اختبار GIF/APNG بـ64 إطارًا وشاشة 4000x4000 يتوقع رفضًا نظيفًا لا OOM.

**قبول:** لا يتجاوز فك أي صورة الميزانية المعلنة، والاختبار يثبت ذلك.

---

### B-005 -- الخطوط: السقف على المضمّن فقط، لا على cosmic-text

**هل العيب دقيق؟** الجوهر نعم، لكن التوصيف السابق كان أوسع من اللازم. التوضيح:

1. **خطوط النظام غير متأثرة.** `font_system()` يبدأ بـ `FontSystem::new_cached()` (`fonts/src/lib.rs:76-83`)، أي مسح fontconfig/fontdb بلا أي سقف 16MiB. خط Noto CJK المثبّت على النظام يعمل ولو كان 26MB. لهذا لا يظهر العيب في المستهلك الأول (خطوطه 244KB و176KB) ولا في المستهلك الثاني (لا يضمّن خطوطًا).
2. **السقف على الخطوط المضمّنة فقط.** كل `load_font_data` يمر أولًا عبر `push_deferred` (`fonts/src/lib.rs:95-99`)، الذي يرفض إذا بلغ عدد المدخلات 64 أو تجاوز مجموع البايتات 16MiB (`fonts/src/load.rs:10-11, 36-52`). هذا يشمل المسار القياسي في iced: `iced_winit` يستدعي `compositor.load_font` لكل خط في `settings.fonts` (`iced_winit-0.14.0/src/lib.rs:601-603`)، و`BitrasCompositor::load_font` يمرّره إلى الـ backend (`integration/iced/src/compositor.rs:575-576`)، وكل الـ backends تمرّره إلى `bitras_fonts::load_font_data` (`backends/software/src/execute.rs:802`؛ `backends/opengl/src/lib.rs:4289`؛ `backends/vulkan/src/lib.rs:303`؛ `backends/webgpu/src/lib.rs:349`).
3. **السقف تراكمي لعمر العملية، وليس للبداية فقط.** `drain_deferred` ينسخ الطابور ولا يفرّغه (`fonts/src/load.rs:56-59`)، فكل خط مضمّن يبقى محسوبًا في الميزانية حتى نهاية العملية. أي تطبيق يحمّل أكثر من 64 خطًا (حتى لو صغيرة) أو يتجاوز 16MiB إجمالًا سيرفض كل ما يأتي بعد ذلك. تعليق `fonts/src/lib.rs:89-94` يقول إن الخط المتأخر "no longer silently lost"، لكن `push_deferred` ما زال يرفضه بصمت إذا تجاوز الميزانية -- توثيق يناقض الشيفرة.
4. **الفشل صامت فعلًا.** `load_font_data` تعيد `()`، وعند الرفض تعود مبكرًا (`fonts/src/lib.rs:95-103`). التحذير يُطبع مرة واحدة فقط بعمر العملية (`OVERFLOW_WARNED.call_once` في `load.rs:13, 41-46`)، بلا اسم الخط أو حجمه، وقد لا يظهر أصلًا في تطبيق يُطلق من سطح المكتب. حتى التعليقات الداخلية متضاربة: `fonts/src/tests.rs:82` يسمّي السقف "per-entry 16MiB"، بينما التنفيذ تراكمي على الطابور كله.
5. **أرقام واقعية (مقاسة على هذا الجهاز):** `NotoSansCJK-Regular.ttc` = 18.6MB، و`NotoSerifCJK-*.ttc` = 25.0-26.0MB، و`NotoColorEmoji.ttf` = 10.8MB. أي أن خط CJK واحدًا مضمّنًا يتجاوز السقف وحده؛ وخط الإيموجي يمرّ وحده لكنه يستهلك ثلثي الميزانية. في Flatpak/AppImage أو نظام بلا خطوط CJK مثبّتة، هذا يعني tofu مباشرة.
6. **تصحيح الأولوية:** P2 افتراضيًا (لا يمسّ التطبيقات التي تعتمد على خطوط النظام)، وP1 لأي تطبيق يضمّن CJK/إيموجي أو عدة أوزان. العيب الحقيقي ليس "cosmic-text لا يدعم الخطوط"، بل **طبقة `bitras-fonts` ترفض بيانات مشروعة بصمت وبميزانية صغيرة غير قابلة للضبط**.

**الإصلاح:**
1. `load_font_data -> Result<(), FontLoadError>`، وإرجاع خطأ بسبب الرفض وحجمه.
2. ميزانية لكل خط + ميزانية كلية قابلة للضبط من التطبيق (مع افتراضي أعلى، مثل 64MiB).
3. بعد الإنهاء الأولي، استبدال الاحتفاظ بالبايتات كاملة ببصمات (hashes) للـ dedup، وتحرير الطابور -- لأن `drain_deferred` غير المدمّر يضاعف ذاكرة كل خط مضمّن لعمر العملية.
4. تسجيل كل رفض باسم/حجم الخط وسببه، لا مرة واحدة.
5. اختبار بخط صناعي 20MB يتوقع نجاحًا أو خطأً صريحًا، واختبار 65 خطًا يتوقع خطأً صريحًا.

**قبول:** لا خط مضمّن يُرفض بصمت، ويمكن لتطبيق يضمّن Noto Sans CJK أن يعمل أو أن يعرف بالضبط لماذا فشل.

---

### B-006 -- صيغ الصور والسقوف

**الإصلاح:**
- إضافة WebP وAVIF على الأقل (crate `image` أو مستقبلات مخصصة).
- رفع/تكوين `MAX_IMAGE_BYTES` و`MAX_IMAGE_PIXELS`.
- توحيد امتدادات `read_icon_file` مع الصيغ المدعومة.
- رسالة خطأ مرئية بدل صورة مفقودة.

**قبول:** WebP/AVIF تعمل، وصورة 48MP تُقبل أو تُرفض برسالة واضحة.

**حالة التنفيذ (F-175):** أُضيف WebP (lossy/lossless/alpha، وأول إطار من
الرسوم المتحركة) عبر `image-webp` 0.2 النقي-رست (MSRV 1.80)، في مسارات
`Handle::Bytes` و`Handle::Path` (امتداد `.webp` مقبول) والصور المضمّنة في
SVG. رُفع السقف الافتراضي إلى 48MP/64MiB، وأصبح كلاهما قابلًا للضبط وقت
التشغيل عبر `BITRAS_MAX_IMAGE_PIXELS` و`BITRAS_MAX_IMAGE_BYTES` (القيم
الموجبة فقط؛ الفراغ/الصفر/غير الرقمي يعود للافتراضي)، وسقف قراءة
`Handle::Path` أصبح هو سقف البايت نفسه بدل 8MiB منفصلة. فشل فك الترميز أصبح
يحمل سببًا (تجاوز سقف البايت مع اسم المتغيّر، تجاوز سقف البكسلات مع
الأبعاد المعلنة، صيغة غير مدعومة، أو ملف تالف/مقتطع) ويُطبع مرة واحدة لكل
handle (بحد 128) بدل تحذير عام واحد؛ ورسائل `load_image` تحمل السبب.
AVIF/TIFF/ICO خارج النطاق عمدًا وموثّقة كعمل لاحق. الاختبارات: 44 اختبار
`image_render` خضراء بما فيها WebP lossy/lossless-alpha والتقطيع، وحدود
السقف، ورسائل الفشل.

---

### B-007 -- كاش SVG

**المشكلة:** الكاش يرفض أي مستند يتجاوز 1MiB (`integration/iced/src/svg.rs:15, 47-50`)، بينما المحلل يقبل حتى 4MiB (`core/src/svg/mod.rs:737`)؛ لذلك أي مستند بين 1 و4MiB يُعاد تحليله عند كل `measure_svg`/`draw_svg`. كل تحليل يفتح خيطًا بمكدس 64MiB وينتظر انتهاءه (`core/src/svg/mod.rs:524-534`) -- لا تسرّب خيوط لأن `join` فوري، لكن الكلفة تتكرر كل إطار. الأولوية P2 لأنها لا تمسّ الأيقونات الصغيرة.

**الإصلاح:**
- توحيد سقف المستند مع المحلل (4MiB) وميزانية كلية (16MiB مثلًا).
- إعادة استخدام خيط/خزان بدل `spawn` لكل تحليل، أو تحليل مباشر للوثائق الضحلة.
- اختبار SVG 2MiB يثبت عدم إعادة التحليل كل إطار.

**قبول:** لا `spawn` متكرر لكل إطار، والذاكرة محدودة.

---

### B-008 -- التغليف والنشر

**الإصلاح:**
1. `version` لكل path dependency داخلي.
2. نشر `bitras-core` ثم `bitras-fonts` ثم الـ backends ثم `bitras-iced`.
3. حل اعتماد `cosmic-text` المحلي: النسخة المضمّنة هي **0.19.0** (`third_party/cosmic-text/Cargo.toml:4`، `Cargo.lock:635`). يلزم إضافة `version = "0.19"` بجانب `path` ونشر الـ fork أو الاعتماد على إصدار منشور متوافق، لأن `cargo package` يستبدل المسار بإصدار registry.
4. `repository/homepage/documentation/readme` لكل manifest.
5. توحيد إصدارات animation إلى 0.3.3 أو ترقيتها.
6. ~~`cargo package --workspace` في CI~~ -- بائد بقرار B-008؛ البديل بوابة الحزم الخالية من patch (F-176).

**حالة التنفيذ (F-170):** أُضيف `version` لكل تبعية داخلية، ووُحّدت عائلة
animation على 0.3.3، وأُضيفت metadata (repository/description/license) مع
`publish = false` للأدوات والأمثلة. الحزم الطرفية تُحزم فعليًا:
`bitras-core`، `bitras-animation`، `bitras-fonts`، `bitras-layer-shell`،
`bitras-tray`. لكن Cargo يحل التبعيات الداخلية من crates.io أثناء تحضير
الحزم اللاحقة ويتجاهل `[patch]`، لذا يلزم نشر متدرّج فعلي (core <- fonts <-
backends <- iced). كذلك النسخة المضمّنة تحوي ما لا تحويه 0.19.0 المنشورة: `FontSystem::new_cached`
(موجودة أصلًا في مصدر hecrj المورّد @`6adc236`، غير المنشورة) و`variations`
(patch محلي وحيد -- صفر مطابقات في المصدر الأصلي)، و`bitras-fonts` ما زالت
`publish = false`.

**قرار صاحب المشروع (2026-12-14):** لا علاقة للمشروع بـpop-os ولا اعتماد
على تعاونها أو على إصداراتها. الاستخدام الداخلي يبقى كما هو:
`third_party/cosmic-text` بالـ`path` مع patch الـ`variations`. `bitras-fonts`
تبقى `publish = false`، ولا يُنشر أي crate يعتمد على الـpatch؛ سلسلة النشر
المتدرّج تتوقف عند ما لا يحتاجه (`bitras-core` وما شابه). إن لزم نشر عائلة
الخطوط لاحقًا، فالمسار الوحيد هو fork باسم مستقل تملكه (مثل
`bitras-cosmic-text`)؛ النشر تحت اسم `cosmic-text` غير ممكن -- الاسم محجوز
على crates.io لمالكه الأصلي، والترخيص لا يمنح حق النشر تحته -- و`--no-verify`
مع ترك ترقيع `variations` للمستهلك **مرفوض**. مسار التوحيد الموثّق أصبح:
iced 0.15-dev من git + patch `[patch."https://github.com/hecrj/cosmic-text.git"]`
إلى `third_party/cosmic-text` (أساس hecrj `6adc236`)، بدل جسر 0.14
(`iced_graphics`/`iced_tiny_skia`/`cryoglyph`). التفاصيل في
`docs/cosmic-text-unification.md` و`third_party/cosmic-text/VENDOR.md`.

**قبول (معدّل):** `bitras-core` وما لا يعتمد على الـpatch يُحزم/يُنشر عند
الطلب؛ `bitras-fonts` وما فوقها تبقى path-only (`publish = false`) -- لا نشر
على crates.io في هذه المرحلة؛ الاستهلاك الرسمي عبر vendor/path مع patch
التوحيد الموثّق (iced 0.15-dev + hecrj cosmic-text).

**حالة الإغلاق (F-176، 2026-12-15):** طُبّق القرار على المستودع:
`publish = false` في `bitras-fonts` (كان) و`bitras-software`/`bitras-opengl`/
`bitras-vulkan`/`bitras-webgpu`/`bitras-iced`، وقُصرت بوابة CI للحزم
الطرفية على الحزم الخالية من الـpatch وتتحقق الآن بالكامل بلا `--no-verify`
(`bitras-core`، `bitras-animation`، `bitras-layer-shell`، `bitras-tray`).
التحقق: الأربع تُحزم وتُبنى من الـtarball بنجاح (exit 0)؛ `bitras-fonts`
يُجهّز الـtarball لكن التحقق يفشل ضد cosmic-text 0.19.0 المنشورة
(`FontSystem::new_cached` و`CacheKey::variations` غير موجودين) -- وهذا بالضبط
سبب بقائها path-only ورفض `--no-verify`؛ `bitras-software` يفشل في التحضير
لأن `bitras-core` غير منشورة ("no matching package named bitras-core") --
حدّ النشر المتدرّج؛ و`bitras-iced` يفشل أبكر عند التحقق من الـmanifest لأن
تبعيتَي `iced_core`/`iced_graphics` من git بلا شرط إصدار. لا شيء من المشروع
على crates.io (فهرس crates.io sparseIndex لا يحوي `bitras-core`). بوابة
`cargo package --workspace` القديمة بائدة بهذا القرار، والبديل هو الحزم
الأربع أعلاه.

---

### B-009 -- CI

**الإصلاح:**
- workflow واحد (دمج `ci.yml` و`gates.yml`).
- `cargo test --workspace` + `cargo fmt --check` + `cargo package`.
- إزالة `continue-on-error` بعد إصلاح اختبارات GPU الأربعة.
- تشغيل اختبارات animation/Lottie/layer-shell/tray.
- اختبار مثال iced.

**حالة التنفيذ (F-171):** دُمج `ci.yml` و`gates.yml` في workflow واحد:
`cargo test --workspace` (يشمل animation/Lottie/layer-shell/tray)،
`cargo fmt --check`، `clippy --workspace --all-targets`، الحزم الطرفية
`cargo package --no-verify`، GPU صارم حاجز على xvfb+llvmpipe/lavapipe،
مصفوفة الميزات، MSRV 1.90، وبوابتا pixel/perf. Triggers على master و
main فقط. مثال iced الكامل ما زال B-015 (لم يُنفّذ بعد). (تحديث 2026-12-15: أُنجز في B-015/F-177.)

**قبول:** أي كسر في أي حزمة يُسقط الفرع (باستثناء بوابة A2 المرجعية
حتى تكتمل متجهاتها).

---

### B-010 -- اللقطات

**المشكلة (مصحّحة):** مسار iced الفعلي هو `compositor.screenshot` (`iced_winit-0.14.0/src/lib.rs:1637-1652`)، ويعيد أوامر آخر إطار معروض على سطح offscreen: Software (`backends/software/src/execute.rs:906`) وVulkan (`backends/vulkan/src/lib.rs:1159-1166`) وWebGPU (`backends/webgpu/src/lib.rs:396-403`) توفر `new_offscreen` و`copy_framebuffer`؛ OpenGL وحدها تعيد `None` (`backends/opengl/src/lib.rs:4480-4484`) فيُطبع تحذير وتُعاد `Vec` فارغة. الادعاء السابق "فارغة على كل GPU" غير صحيح، وادعاء "غير مطابقة للشاشة" غير مثبت لأن المسار يعيد `last_commands` كما عُرضت (`integration/iced/src/compositor.rs:1014-1044`). مسار `Renderer::screenshot` في `integration/iced/src/renderer.rs:720-765` يعمل فقط مع feature `software` ويعيد PNG من المشهد المحتفظ به. كذلك مسار الالتقاط الخارجي الذي يستخدم `encode_frame_png` (`compositor.rs:895-918`) يفشل على WebGPU لأنها تعيد `None` (`backends/webgpu/src/lib.rs:391-393`)، بينما `window::Action::Screenshot` يعمل عبر `copy_framebuffer`.

**الإصلاح:** إضافة `new_offscreen` لـ OpenGL (سياق EGL إضافي) أو readback من الـ FBO الحالي عند الطلب؛ وإرجاع `Result`/خطأ صريح بدل `Vec::new()`؛ واختبار لقطة لكل backend.

**قبول:** لقطة OpenGL تعمل أو تفشل بخطأ صريح، واختبار لكل backend.

---

### B-011 -- التوثيق

تصحيح فوري:
- README: SVG extras مفعّلة افتراضيًا، لا opt-in.
- README: جدول الكراتين يضم animation/bitras/lottie.
- PROJECT_CONTEXT: إزالة "skeleton" و"no CI/no git" وأوامر `x11`/`tiny-skia-reference` غير الموجودة.
- `core/src/svg/mod.rs:506`: إزالة "resvg feature".
- `core/src/scene.rs:879-883`: OpenGL ينفّذ separable عبر F-117 وليس SourceOver.
- وثّق `BITRAS_BACKEND` وحدود المنصات.

---

### B-012 -- API

إعادة تصدير `RectNode`, `TextNode`, `ImageNode`, `SvgNode`, `PathNode`, `Fill`, `BlendMode`, `TextDirection`, `SvgDocument`, `Material`, `Gradient`, `Shadow`, `ClipRule`... وإضافة `#[non_exhaustive]` أو سياسة SEMVER واضحة.

**حالة التنفيذ (F-172):** أُضيفت كل الأنواع المذكورة إلى `core/src/api.rs`
مع تعاقدات stroke/dash و`SvgError`/`MAX_SVG_BYTES`، ووُثّقت سياسة SemVer
(إضافي داخل الخط الثانوي، والحذف في إصدار كاسر مع deprecation حيث ممكن).
اختبار تجميعي يثبّت التصدير؛ `bitras-core` 545/545 وclippy نظيف.

---

### B-013 -- مخزن الصور

عزل المخزن لكل renderer/مستند، إضافة `clear()` للمخزن كله (`unregister_image` الفردي موجود في `core/src/image_store.rs:379` لكنه لا يصلح لإعادة الضبط)، إرجاع `Result<ImageId>` أو `Option` (حاليًا بافر غير صالح يُعيد معرفًا يصبح lookup miss صامتًا)، ونقل `#[must_use]` إلى `register_image` (حاليًا على `ShelfPacker` في `core/src/image_store.rs:120-122`).

**حالة التنفيذ (F-173):** `register_image` صار
`#[must_use] Result<u64, ImageStoreError>` يرفض الأبعاد الصفرية/الفيض/طول
RGBA8 غير المطابق/الصورة الأكبر من ميزانية المخزن، وأُضيف
`clear_image_store()` مع إبقاء عدّاد المعرفات تراكميًا (لا alias للمقابض
القديمة). `ImageScope` RAII يملك صور renderer أو مستند ويحرّرها عند
`clear`/`Drop`، والـrenderer وذاكرة SVG تستخدمانه؛ استبدال رسوم متحركة
يحرّر الإطارات القديمة غير المعاد استخدامها. الميزانية (256 مدخلًا/256MiB)
تبقى على مستوى العملية. الأدلة: core 546/546 + 2/2 تكامل، iced 168/168،
وclippy نظيف.

---

### B-014 -- الكاشات

استبدال `clear()` الكامل بـLRU/إخلاء تدريجي، على نمط كاشات software (`MAX_GLYPH_CACHE_BYTES`, `MAX_SHADOW_CACHE_BYTES`).

**حالة التنفيذ (F-174):** كل كاش "امسح الكل" عند حدّ أقصى صار يُخلي
الأقدم تدريجيًا (LRU/الأقدم إدخالًا) بدل تفريغ كل المحتوى:
`png_dims` في iced (128؛ اختبار يثبت بقاء 127 من 128)، كاش COLR في
fonts (256؛ `ColrCache` بـ`HashMap` + طابور LRU مع اختبار)، كاش تخطيط
النص في Vulkan وWebGPU (عدديًا 1024 و32MiB)، `rounded_cache` في OpenGL
(64)، `svg_raster_cache` و`backdrop_cache` في software (8)،
`template_paths` (128) و`mask_tiles` (ميزانية البايت) في software عبر
طوابير إدراج، و`svg_split` في core (16). تبقى الإفراغات الكاملة حيث هي
مرتبطة بمورد أو جيل: إعادة بناء أطلس/تغيير الحجم في pipeline، تغيّر
`bitras_fonts::version()`، ومسح اختبارات. الأدلة: `cargo test
--workspace` أخضر (core 547، software 238، iced 169، vulkan 123،
webgpu 120، opengl 100+1 متجاهل)، strict GPU على DISPLAY=:0.0،
pixel/perf gates (perf: raster 0.849 WIN، GATE-PASS)، clippy/fmt نظيفان.

---

### B-015 -- التبنّي

**مغلق -- F-177 (2026-12-15).**

- `integration/iced/examples/iced_app.rs`: تطبيق iced 0.15 كامل (عدّاد، شريط تقدم، حقل نص، تبديل سمة) يرسم بـ`BitrasRenderer`؛ وضع `--smoke` يقدّم إطارًا واحدًا على الأقل ثم يخرج بـ0.
- `docs/iced-0.15-guide.md`: دليل تركيب/هجرة -- `Cargo.toml` للمستهلك (نفس rev iced + patch cosmic-text في جذر الـworkspace)، اختيار الـbackend، جدول الفروقات من iced 0.14/`iced_tiny_skia`، والتحقق/التشخيص.
- CI: مهمة `iced-example` تشغّل المثال تحت xvfb بالـsoftware backend.
- عائق iced 0.15-dev موثّق: `iced_renderer` يرفض بناء release بلا `wgpu`/`vello-cpu`، لذا المثال يفعّل `vello-cpu` فقط (لا يُشغَّل أبدًا).
- تحقق خارجي: مستهلك مستقل في `/tmp` بنفس الـ`Cargo.toml` الموثّق بنى وعرض إطارًا وخرج بـ0.

---

### B-016 -- animation/Lottie

توحيد الإصدار (0.3.3)، وجدول دعم Lottie في README (المستويات موثّقة فعلًا في `integration/lottie-bitras/src/lib.rs:1-40` لكنها غائبة عن وثائق المستخدم)، وCI للكراتين.

**مغلق -- F-178/F-179 (2026-12-15).**

- الإصدار: عائلة animation موحّدة على 0.3.3 في الـmanifests الثلاثة و`Cargo.lock` (أُنجز في F-170).
- README: قسم "Lottie imports" بجدول L0/L1/L2 مطابق للمُنفَّذ، وأمر `lottie_report` التشخيصي، وقائمة الفجوات المكتشفة.
- CI: مهمة `animation` حاجزة ومسمّاة تختبر `bitras-animation` و`bitras-animation-bitras` و`bitras-animation-lottie` وحدها.
- أثناء التوثيق انكشفت ثغرة صامتة: خاصية `tm` (time remapping) كانت تُهمل بلا تقرير؛ صارت تُسجَّل في `Report::unsupported` مع اختبار انحدار (F-178).
- تحقق: 93 ناجحًا، 1 متجاهلًا، 0 فاشل في 16 مجموعة؛ clippy للكراتين الثلاث نظيف؛ `fmt --check` وYAML نظيفان.

---

### B-017 -- النظافة

`cargo fmt --all` + إضافة `cargo fmt --check` إلى CI. القياس الحالي: 1883 hunk في 115 ملفًا؛ أول انحرافات `animation/src/animation.rs` عند السطرين 140 و301.

---

### B-018/B-019/B-020 -- مؤجلة

- Windows/macOS: بعد استقرار Linux؛ تُوثّق كغير مدعومة صراحةً.
- WebGPU في المتصفح: أُزيل ادعاء المتصفح/wasm من توثيق `bitras-webgpu` (F-180)؛ الدعم لاحقًا مع wasm.
- الإتاحة: طبقة تطبيق/مرحلة لاحقة (iced 0.14 نفسه لا يوفرها).

---

## 4) خطة المراحل

### المرحلة 0 -- إصلاحات فورية (قبل أي إصدار خارجي)
- B-001, B-002, B-003, B-004, B-007, B-010, B-011, B-017.
- B-005 (P2، لكن إصلاحه صغير ونطاقه واضح -- يُنفَّذ مع المرحلة 0 لإنهاء الفشل الصامت).
- الهدف: أول تجربة مستخدم لا تنتهي بصمت خاطئ.

### المرحلة 1 -- جاهزية التوزيع
- B-006, B-008, B-015 (المغلقة من هذه المرحلة: B-009، B-012، B-013، B-014). **مكتملة بالكامل:** F-176/F-177.
- الهدف (بعد قرار B-008): الاستهلاك بـpath/vendor مع patch التوحيد الموثّق بدل `cargo add bitras-iced` (بائد) + مثال يعمل + CI يحمي.

### المرحلة 2 -- نضوج المنتج
- B-016 (مغلق -- F-179)، وتحسينات الإتاحة، وتوثيق Lottie/subset الموسّع (F-182، `docs/lottie-guide.md`)، وقياسات أداء منشورة (F-181، `docs/perf-2026-12-16.md`).

### المرحلة 3 -- منصات إضافية
- B-018/B-019 بعد نضوج Linux، بقرار مالك وميزانية مستقلة.

---

## 5) بوابات القبول

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
BITRAS_STRICT_GPU_TESTS=1 xvfb-run -a cargo test -p bitras-opengl -p bitras-vulkan -p bitras-webgpu
cargo package --workspace   # بائد بقرار B-008 (داخلي فقط)؛ البديل: cargo package -p bitras-core -p bitras-animation -p bitras-layer-shell -p bitras-tray
cargo run -p bitras-iced --example iced_app
```

**بوابات المستهلكين (بعد re-vendor):**
```sh
cd "$HOST_APP_WORKSPACE" && cargo test --workspace
cd "$SECOND_CONSUMER" && cargo test --workspace
```

---

## 6) قرارات النطاق

1. **ليس محرك ألعاب:** لا محرك فيزياء، لا حلقة لعب، لا input/hit-testing داخل النواة. iced يتولى الإدخال.
2. **Linux أولًا:** X11/Wayland هما المنصتان المدعومتان حتى إشعار آخر.
3. **التطبيقات:** الأولوية لـ OSK، لوحات التحكم، أدوات النظام، والواجهات المكتبية.
4. **الأداء:** الكاشات محدودة بميزانيات بايت، لا "امسح الكل".
5. **الأمان:** أي قراءة ملف/شبكة من handle تحتاج سياسة موثّقة وسقوفًا.

---

## 7) سجل التحديثات

| التاريخ | الحدث |
|---|---|
| 2026-12-14 | إنشاء السجل بعد تقييم عدائي شامل؛ تسجيل 20 بندًا وتحديد نطاق التطبيقات. |
| 2026-12-14 | تصحيح B-005 بعد سؤال المالك: السقف على الخطوط المضمّنة فقط، خطوط النظام عبر cosmic-text/fontdb بلا سقف، والسقف تراكمي لعمر العملية؛ الأولوية P2 (P1 مشروط). |
| 2026-12-14 | إغلاق المرحلة 0: B-001..B-005، B-007، B-010، B-011، B-017 (F-163..F-169). المتبقي المفتوح: B-006/B-008/B-009 (P1) وبقية P2. |
| 2026-12-14 | تحقق ثانٍ شامل (B-001...B-020): تصحيح B-007 (P2، >1MiB)، B-010 (OpenGL فقط)، B-016 (Lottie موثّقة في crate)، B-017 (140/301)، B-018 (تحفّظ المنصات)، وتحديث الأدلة. |
| 2026-12-14 | قرار B-008: لا اعتماد على pop-os؛ الاستخدام الداخلي بالـpath مع patch `variations`؛ `bitras-fonts` تبقى `publish = false`؛ إن لزم النشر لاحقًا فبـfork باسم مستقل؛ `--no-verify` وترك الترقيع للمستهلك مرفوضان؛ patch التوحيد الموثّق يبقى المسار الرسمي. |
| 2026-12-15 | iced 0.15-dev من git (rev مثبّتة) بدل iced 0.14؛ التوحيد عبر patch مصدر hecrj cosmic-text إلى `third_party/cosmic-text` (أساس `6adc236` + patch variations)؛ حُذفت vendoring 0.14 (`iced_graphics`/`iced_tiny_skia`/`cryoglyph`) من الشجرة و`exclude`؛ MSRV `bitras-iced` رُفعت إلى 1.93؛ الأمثلة الأربعة (present) وcompositor/raw handles و`build.rs`/`Scale`/`create_surface`+`configure_surface` مهاجرة؛ CI: خلايا clippy لكل من `vulkan` و`opengl` تبني الأمثلة بـ`-D warnings`. التحقق: `DISPLAY=:0.0 cargo test --workspace --no-fail-fast` أخضر بالكامل؛ اختبارات الـGPU الصارمة (`BITRAS_STRICT_GPU_TESTS=1`) خضراء؛ `cargo clippy --workspace --all-targets -- -D warnings` وخلايا vulkan/opengl و`cargo fmt --all -- --check` نظيفة؛ حارس "بلا backend لا يُبنى" ما زال يسقط البناء كما هو مطلوب. |
| 2026-12-15 | إغلاق B-006 (F-175): WebP عبر `image-webp` 0.2 (lossy/lossless/alpha + أول إطار متحرك) في `Handle::Bytes` و`Handle::Path` وصور SVG المضمّنة؛ السقوف الافتراضية 48MP/64MiB وقابلة للضبط عبر `BITRAS_MAX_IMAGE_PIXELS`/`BITRAS_MAX_IMAGE_BYTES`؛ سقف مسار الملف موحّد مع سقف البايت؛ رسائل فشل مسمّاة مرة واحدة لكل handle (بايت/بكسل/صيغة/تلف)؛ AVIF/TIFF/ICO مؤجلة عمدًا. |
| 2026-12-15 | إغلاق B-008 (F-176): تطبيق قرار "داخلي فقط" -- `publish = false` لـ`bitras-fonts` (كان) و`bitras-software`/`bitras-opengl`/`bitras-vulkan`/`bitras-webgpu`/`bitras-iced`؛ بوابة CI الطرفية قُصرت على `bitras-core`/`bitras-animation`/`bitras-layer-shell`/`bitras-tray` وتتحقق الآن بلا `--no-verify`. التحقق: الأربع تُحزم وتُبنى من الـtarball (exit 0)؛ `bitras-fonts` يفشل التحقق ضد cosmic-text 0.19.0 المنشورة (`new_cached`/`variations`)؛ `bitras-software` يفشل التحضير ("no matching package named bitras-core")؛ لا إصدارات على crates.io. بوابة `cargo package --workspace` بائدة. |
| 2026-12-15 | إغلاق B-015 (F-177): مثال iced 0.15 كامل (`integration/iced/examples/iced_app.rs`: عدّاد/تقدم/نص/سمة + `--smoke`) يرسم بـ`BitrasRenderer`؛ دليل تركيب/هجرة `docs/iced-0.15-guide.md` (Cargo.toml للمستهلك بنفس rev iced + patch cosmic-text في جذر الـworkspace، اختيار backend، فروقات 0.14/`iced_tiny_skia`، تشخيص)؛ CI مهمة `iced-example` تحت xvfb. تحقق: المثال يقدّم إطارين ثم يخرج 0، ومستهلك خارجي مستقل بنفس الإعداد بنى وعرض وخرج 0؛ `cargo test --workspace` و`clippy --all-targets` و`fmt --check` خضراء. |
| 2026-12-15 | إغلاق B-016 (F-179) وإزالة ادعاء المتصفح B-019 (F-180)، مع إصلاح صمت time-remapping في Lottie (F-178): جدول L0/L1/L2 في README، مهمة CI `animation` حاجزة، وتوثيق WebGPU كسطح مكتبي فقط. تحقق: 93 ناجحًا/1 متجاهلًا/0 فاشل في 16 مجموعة للكراتين الثلاث، clippy نظيف، `cargo check -p bitras-webgpu --lib` exit 0، YAML يضم 11 مهمة. |
| 2026-12-16 | نشر قياسات الأداء (F-181): بوابة `scripts/ci-perf-gate.sh` خضراء (GATE-PASS مقابل خط أساس 2026-12-10؛ `raster_us` وسيط 808us أي 0.81x، `border_us` 0.42x، `atlas_drops=0`)، مسبار animation 4591ns/op، وbenches criterion للنواة وتهيئة الخطوط؛ الوثيقة `docs/perf-2026-12-16.md` مع لقطة JSON الخام (100 إطار). لا تغيير في كود الإنتاج؛ ملاحظة جانبية: قفل `tools/bench-compare/Cargo.lock` قديم (0.1.0 مقابل manifests 0.3.3) وأُعيد كما كان. |
| 2026-12-16 | توثيق Lottie الموسّع (F-182): دليل مستقل `docs/lottie-guide.md` (تثبيت، API، مصفوفة دعم لكل ميزة مدعومة باختبارات المصرّف، strict/lenient، تشخيص `lottie_report`، كتالوج الأخطاء) + مثال قابل للتشغيل `examples/minimal_compile.rs` مخرجاته مقتبسة حرفيًا في الدليل؛ رابط من README. تحقق: المثال exit 0، اختبارات الكراتين الثلاث 93 ناجحًا/1 متجاهلًا، clippy/fmt نظيفان. لا تغيير سلوكي. |
| 2026-12-16 | إصلاح خلل مبلغ عنه من المستهلك الأول (F-183): `--screenshot --frames 3` كان يخرج 1 رغم كتابة PNG لأن `screenshot_written` كان محليًا لكل present؛ صار حقلًا مستمرًا على الـcompositor (يُصفَّر عند كل محاولة، يُضبط عند نجاح الكتابة فقط) فالخروج الصادق عند الفشل الحقيقي باقٍ. تحقق حي قبل/بعد بالمثال `iced_app`: قبل exit 1 مع PNG، بعد exit 0 مع PNG (FRAMES=2 و=1)، ومسار مستحيل exit 1. اختبارات `bitras-iced` 178 ناجحًا وclippy نظيف. نسخة vendor في المستهلك الأول تلتقط الإصلاح عند مزامنتها التالية (لم تُنفّذ هنا). |
| 2026-12-16 | دمج فرع الترقية في الفرع الرئيسي: `upgrade/iced-0.15-dev` (عند `f7fcde2`) دُمج في `main` بـfast-forward من `2ec34e5` (14 التزامًا، 132 ملفًا) بقرار المالك؛ الفرع الرئيسي الآن في نفس محتوى فرع الترقية المختبر، و`docs/plans/` غير المتعقب السابق كما هو. بلا push. |
| 2026-12-16 | تنظيف وتوثيق (F-185/F-186): حُدّث قفل `tools/bench-compare/Cargo.lock` إلى manifests 0.3.3 (كان 0.1.0) والتُزم (`8658e74`) مع تحقق `--locked` وتشغيل bench فعلي؛ وعُلّم بندا sec.0 (1) لا P0/P1 مفتوح و(7) المشروعان المستخدِمان بأدلة التجديد في نصّيهما (المستهلك الأول `e161647`، المستهلك الثاني لقطة `dfe8042`) مع بقاء مزامنة F-183 في نسختيهما عند vendor sync التالية. |
| 2026-12-16 | إغلاق بقايا التقييم الذري 2026-12-14 خارج جدول B (F-187..F-191): هوية tray محايدة ومراجع المشروع القديم في تعليقات الكود، `pop_transform` بلا panic، واجهة تسجيل `BITRAS_LOG` (البنر صامت افتراضيًا) مع تدقيق الوحدات المكتبية الأربع (إبقاء موثق)، عقدا خطأ SVG/خطوط فاسدة، CONTRIBUTING ونقل دليل A2، وdoc-tests أولى. تحقق: `cargo test --workspace` 1446 ناجحًا/0 فاشل، clippy وfmt نظيفان. |
| 2026-12-16 | خصوصية المستهلك: أُزيلت أسماء مشاريع خاصة من تعليقي الكود الوحيدين ومن تعليق `.gitignore`، واستُبدلت بصياغة محايدة (أول مستهلك/تطبيق مضيف/مشروع شقيق خاص)، ووُثّقت القاعدة في `CONTRIBUTING`. فحص المصادر والإعدادات المتعقبة نظيف؛ واستُكملت تنقية الوثائق والسجلات (F-193). |
| 2026-12-16 | تنقية الخصوصية الكاملة (F-193): استُبدلت أسماء المشاريع الخاصة في الوثائق والسجلات كافة بصياغة محايدة (تطبيق مضيف/المستهلك الأول والثاني)، مع الحفاظ على التواريخ والالتزامات والأدلة وإضافة ملاحظات حجب في الملفات التاريخية وإعادة تسمية سجل A2. فحص الـworkspace نظيف. |

---

## 8) سجل التحقق (الجولة الثانية -- 2026-12-14)

**اللقطة:** `HEAD = ba87bc5` + تعديل محلي غير متعلق بالتحقق في `Cargo.toml` (`[profile.dev.package."*"] debug=false`).

| البند | الحكم | ملاحظة التحقق |
|---|---|---|
| B-001 | مطابق | iced يمرّر `None` (`iced_graphics-0.14.0/src/compositor.rs:21-27`)؛ Bitras يقرأ `BITRAS_BACKEND` فقط (`compositor.rs:355-358`) ويعود إلى software (`:449-453`)، والمتغير غائب عن README/PROJECT_CONTEXT. README:47 يذكر أن software هو الافتراضي، لذا "بصمت" تعني غياب سطر الإقلاع لا إخفاء الافتراضي. |
| B-002 | مطابق | `Data::Path -> None` (`svg.rs:116`)، قياس 100x100 (`:162-165`)، رسم صامت (`:194-196`)، `DECISIONS.md:255`. واجهة iced القياسية `Svg::from_path` موجودة (`iced_widget-0.14.2/src/svg.rs:90-91`). |
| B-003 | مطابق | `decode_jpeg` (`image_render.rs:508-565`) بلا EXIF؛ المرجع `iced_graphics-0.14.0/src/image.rs:64-136` يطبّق `Orientation` 1-8. |
| B-004 | مطابق | 32MiB/16MP (`image_render.rs:18-19`)، 4 عمليات فك متزامنة (`:68`)، سقف 64 إطارًا (`:290, :477`)، بلا ميزانية بايتات؛ 16Mx4x64 ~ 4GiB. |
| B-005 | مطابق | بعد تصحيح الجولة الأولى: السقف على المضمّن فقط، تراكمي لعمر العملية، P2 (P1 مشروط). |
| B-006 | مطابق | sniffing عند `image_render.rs:302-317`، امتدادات المسارات `:735-738`؛ لا WebP/AVIF/TIFF/ICO. |
| B-007 | مطابق (مصحّح) | الكاش يرفض >1MiB (`svg.rs:15, 47-50`) والمحلل يقبل 4MiB (`core/src/svg/mod.rs:737`)؛ كل تحليل يفتح خيط 64MiB وينتظره (`:524-534`). الأولوية خُفّضت إلى P2. |
| B-008 | مطابق | `bitras-core` تُحزم (exit 0، 49 ملفًا)؛ `bitras-software` تفشل: "bitras-core does not specify a version"؛ `bitras-fonts` تفشل: "cosmic-text does not specify a version" (المضمّن 0.19.0) + `publish = false`؛ لا repository/homepage/documentation. |
| B-009 | مطابق | لا ذكر لـ animation/Lottie في أي workflow؛ `ci.yml:26` و`gates.yml:17` يختبران 4 حزم فقط؛ `gpu-backends` بـ`continue-on-error` (`ci.yml:56`)؛ `gates.yml:17-18` تكرار و`:28` `continue-on-error`؛ لا fmt/package gate. |
| B-010 | مصحّح | iced يستدعي `compositor.screenshot` (`iced_winit-0.14.0/src/lib.rs:1637-1652`)؛ OpenGL فقط تعيد `None` (`opengl/src/lib.rs:4480-4484`) -> `Vec` فارغة + تحذير؛ Vulkan (`:1159-1166`) وWebGPU (`webgpu/src/lib.rs:396-403`) توفر offscreen. أُزيل ادعاء "غير مطابقة للشاشة" لعدم ثبوته: المسار يعيد `last_commands` كما عُرضت (`compositor.rs:1014-1044`). |
| B-011 | مطابق | README:53-54 تقول "opt-in" لكن `core/Cargo.toml:21` و`integration/iced/Cargo.toml:11` يفعّلانها افتراضيًا؛ PROJECT_CONTEXT:35-36 "skeleton"، :57-58 features غير موجودة، :61 "no CI/no git"؛ `core/src/svg/mod.rs:506` "resvg feature" غير موجود؛ `scene.rs:878-884` يخالف F-117. |
| B-012 | مطابق | `core/src/api.rs:8-15` يصدّر 8 عناصر فقط؛ لا `#[non_exhaustive]` في الشجرة. |
| B-013 | مطابق | 256/256MiB (`image_store.rs:16-20`)، `OnceLock` عالمي (`:93`)، لا `clear()`، `unregister_image` فردي فقط (`:379`)، و`#[must_use]` على `ShelfPacker` (`:120-122`) لا على `register_image` (`:233`). |
| B-014 | مطابق | `png_dims` تمسح الكل عند 128 (`image_render.rs:710-716`)؛ COLRv1 تمسح عند 256 (`fonts/src/colr.rs:61-64`). |
| B-015 | مطابق | لا مثال iced كامل (`integration/iced/examples/` بوابات backend فقط)؛ `examples/` تستخدم `bitras-software` مباشرة؛ لا دليل تركيب/هجرة في README. |
| B-016 | مطابق جزئيًا | 0.3.0 وغياب CI صحيحان؛ لكن مستويات Lottie موثّقة في `integration/lottie-bitras/src/lib.rs:1-40`، فالتصحيح: غائبة عن README لا عن الشيفرة. |
| B-017 | مطابق (مصحّح) | `rustfmt --check animation/src/animation.rs` يفشل عند 140 و301؛ `cargo fmt --all -- --check` = 1883 hunk في 115 ملفًا؛ لا fmt gate في CI. |
| B-018 | مطابق بتحفّظ | `NativeWindowPlatform` = Xlib/Xcb/Wayland فقط (`core/src/backend.rs:128-133`)، وVulkan WSI يطلب xlib/wayland فقط (`context.rs:116-127`)؛ لا cfg(windows/macos) ولا wasm. مسار software عبر softbuffer قد يُبنى نظريًا على Windows/macOS بلا اختبار/CI، لذا "غير مدعومة رسميًا" أدق من "لن تعمل". |
| B-019 | مطابق | التوثيق يدّعي المتصفح عبر web-sys/wasm-bindgen (`backends/webgpu/src/lib.rs:15-22`) بينما التنفيذ يستخدم `pollster::block_on` (`:398`) ولا تبعيات wasm في Cargo.toml. |
| B-020 | مطابق | لا accesskit/AT-SPI في Bitras ولا في تبعيات iced 0.14. |

**أوامر التحقق الرئيسية:**
- `cargo package -p bitras-core --no-verify --allow-dirty` -> exit 0 (49 ملفًا، 1.2MiB).
- `cargo package -p bitras-software --no-verify --allow-dirty` -> exit 101 (bitras-core بلا version).
- `cargo package -p bitras-fonts --no-verify --allow-dirty` -> exit 101 (cosmic-text بلا version).
- `cargo fmt --all -- --check` -> exit 1 (1883 hunk/115 ملفًا)؛ `rustfmt --check animation/src/animation.rs` -> exit 1.

---

## تحديث 2026-12-20 (F-306): حدود التغليف

- ضمن B-008 أُضيف `publish = false` إلى `bitras-layer-shell` (لأنها تعتمد على path داخلي) وإلى `bitras-animation-bitras` و`bitras-animation-lottie` وأمثلة `widget-kit`/`widget-iced`؛ بقية الحزم كانت تحمله أصلًا.
- الحزمة الوحيدة القابلة للتحزيم والتحقق هي `bitras-tray`؛ بوابة CI صارت `cargo package -p bitras-tray`.
- المرجع الحالي لخريطة الوثائق: `docs/README.md`؛ وسجل الإصلاحات مفهرس في `FIX_LOG.md` مع الأرشيف في `docs/fix-log/`.
