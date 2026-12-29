mod loosens; use std::io::BufRead;
// before \x1f after per line (escaped newlines); prints ask/ok and why
fn un(s:&str)->String{s.replace("\\n","\n").replace("\\t","\t")}
fn main(){for l in std::io::stdin().lock().lines(){let l=l.unwrap();let mut p=l.split('\u{1f}');let b=un(p.next().unwrap());let a=un(p.next().unwrap());println!("{:?}",(if std::env::var_os("CLEAR").is_some() {loosens::clearly_loosened} else {loosens::loosened})(&b,&a));}}
