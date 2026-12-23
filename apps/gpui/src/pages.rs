//! Global pages leave the conversation layout and live terminal viewers mounted in memory.
use super::*;
impl Desk {
    pub(super) fn global_page(&self, width: f32, p: &Palette, cx: &mut Context<Self>) -> Div {
        let mut page = col().flex_1().h_full().overflow_hidden();
        if let Some(message) = self.error {
            page = page.child(row().px_3().child(message));
        }
        let inner = match self.tools.page {
            Page::Coding => unreachable!(),
            Page::Inbox => self.pane(Pane::Inbox, None, p, cx),
            Page::Home => col()
                .size_full()
                .justify_center()
                .gap_3()
                .px(px(navigation::inset(width)))
                .child(svg().data(BRAND).size(px(46.)).text_color(color(&p.text)))
                .child(button("coding", "编程", Intent::Page(Page::Coding), p, cx).justify_start())
                .child(
                    button("models", "模型", Intent::Page(Page::Settings), p, cx).justify_start(),
                )
                .child(
                    button(
                        "defaults",
                        "会话默认值",
                        Intent::Page(Page::Settings),
                        p,
                        cx,
                    )
                    .justify_start(),
                )
                .child(
                    button(
                        "add-provider",
                        "添加提供商",
                        Intent::Page(Page::Providers),
                        p,
                        cx,
                    )
                    .justify_start(),
                ),
            Page::Create => col().size_full().p_4().gap_2().child("在全局中新建").child(
                button(
                    "kind-provider",
                    "模型提供商",
                    Intent::Page(Page::Providers),
                    p,
                    cx,
                )
                .justify_start(),
            ),
            Page::Settings | Page::Providers => {
                let wide = width >= 600.;
                let mut settings = div()
                    .flex()
                    .size_full()
                    .min_h_0()
                    .when(!wide, |v| v.flex_col());
                if wide || self.tools.page == Page::Settings {
                    let side = col()
                        .p_3()
                        .gap_1()
                        .flex_none()
                        .when(wide, |v| v.w(px(200.)).h_full().bg(color(&p.panel)))
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("全局"),
                        )
                        .when(wide, |v| {
                            v.child(
                                button("prefs", "偏好设置", Intent::Page(Page::Settings), p, cx)
                                    .justify_start(),
                            )
                        })
                        .child(
                            button(
                                "providers-nav",
                                "模型提供商",
                                Intent::Page(Page::Providers),
                                p,
                                cx,
                            )
                            .justify_start(),
                        )
                        .when(wide, |v| v.child(flex()))
                        .child(
                            button("create-here", "在此新建", Intent::Page(Page::Create), p, cx)
                                .justify_start(),
                        );
                    settings = settings.child(side);
                }
                settings.child(flex().min_h_0().child(self.pane(
                    if self.tools.page == Page::Settings {
                        Pane::Settings
                    } else {
                        Pane::Providers
                    },
                    None,
                    p,
                    cx,
                )))
            }
        };
        page.child(inner)
    }
}
