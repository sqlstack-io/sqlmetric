fn main() {
    for sql in std::env::args().skip(1) {
        match sqlbabel_syntax_postgres::parse(&sql) {
            Ok(parsed) => println!(
                "{sql}\n  {:?}\n  gaps={}",
                parsed.statements,
                parsed.gaps.len()
            ),
            Err(error) => println!("{sql}\n  ERR {error:?}"),
        }
    }
}
