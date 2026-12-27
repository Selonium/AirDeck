#[cxx::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("app.h");

        fn airdeck_run() -> i32;
        fn airdeck_is_translucent_theme() -> bool;
        fn airdeck_place_at_tray(ax: i32, ay: i32, card_w: i32, card_h: i32);
    }
}
