//! Сверка поля с эталоном без тестовой обвязки: так его проверяют в WebAssembly.

mod golden;

fn main() {
    let hash = golden::hash();
    println!("{hash}");
    assert_eq!(hash, golden::HASH, "поле отличается от эталона");
}
