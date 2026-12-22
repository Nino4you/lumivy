//! Lazy report page: `lumivy build --split` moves this page and its helpers
//! into `chunks/report.wasm`.

use lumivy::{lazy, view, View};

fn primes(limit: usize) -> Vec<u32> {
    let mut sieve = vec![true; limit];
    sieve[0] = false;
    sieve[1] = false;
    let mut p = 2;
    while p * p < limit {
        if sieve[p] {
            for n in (p * p..limit).step_by(p) {
                sieve[n] = false;
            }
        }
        p += 1;
    }
    sieve
        .into_iter()
        .enumerate()
        .filter_map(|(n, prime)| prime.then_some(n as u32))
        .collect()
}

#[lazy(report)]
pub fn report_page() -> View {
    lumivy::head::title("Lazy-Bericht | Lumivy Fullstack");
    let values = primes(20_000);
    let count = values.len();
    let sum: u64 = values.iter().map(|&n| u64::from(n)).sum();
    let last = values.last().copied().unwrap_or(0);
    view! {
        <section class="page">
            <div class="card">
                <h1>"Lazy-Bericht"</h1>
                <p id="report-summary">
                    "Primzahlen bis 20000: "{count}" / Summe "{sum}" / Letzte "{last}
                </p>
            </div>
        </section>
    }
}
