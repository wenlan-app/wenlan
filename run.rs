mod loosens; mod limit_line; use std::io::BufRead;
// before \x1f after per line (escaped newlines); RULE=1 to 4: only a limit taken out whole
fn un(s:&str)->String{s.replace("\\n","\n").replace("\\t","\t")}
fn main(){let rule:Option<u8>=std::env::var("RULE").ok().and_then(|v|v.parse().ok());
for l in std::io::stdin().lock().lines(){let l=l.unwrap();let mut p=l.split('\u{1f}');let b=un(p.next().unwrap());let a=un(p.next().unwrap());
if rule==Some(5){println!("{:?}",limit_line::limit_line_gone(&b,&a));continue;}
let r=match rule{Some(4)=>loosens::limit_line_gone(&b,&a),Some(k)=>loosens::limit_taken_out(&b,&a,k),None if std::env::var_os("CLEAR").is_some()=>loosens::clearly_loosened(&b,&a),None=>loosens::loosened(&b,&a)};println!("{r:?}");}}
