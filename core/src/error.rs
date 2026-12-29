#[derive(Debug)] pub enum WenlanError{Validation(String),Io(std::io::Error),Other(String)}
impl std::fmt::Display for WenlanError{fn fmt(&self,f:&mut std::fmt::Formatter)->std::fmt::Result{write!(f,"{self:?}")}} impl std::error::Error for WenlanError{}
impl From<std::io::Error> for WenlanError{fn from(e:std::io::Error)->Self{Self::Io(e)}}
impl From<serde_yaml::Error> for WenlanError{fn from(e:serde_yaml::Error)->Self{Self::Other(e.to_string())}}
