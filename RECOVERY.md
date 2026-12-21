# RECOVERY -- BITRAS Render

## Build فشل
1. `git status` -- هل هناك تغييرات غير مcommitted؟
2. `git stash` -- إزالة التغييرات المؤقتة
3. `cargo clean` -- مسح الـ cache
4. `cargo check --workspace` -- إعادة بناء نظيفة

## SESSION.md تعارض (آخر حفظ يفوز)
1. استخدم `git log --oneline` لرؤية آخر commit
2. `git diff SESSION.md` لرؤية الفرق
3. قرّر أي إصدار يحتفظ به

## WIP files ضاعت
1. `git reflog` -- اعثر على commits الضائعة
2. `git cherry-pick <hash>` -- استرجع التغييرات

## API breakage بين bitras وتطبيق المضيف
1. راجع `API_CHANGES.md` في كلا المشروعين
2. `cargo check` في تطبيق المضيف لتأكيد التوافق
3. عدّل imports / traits في تطبيق المضيف حسب الحاجة
