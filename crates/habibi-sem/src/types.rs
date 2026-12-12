use habibi_ast::Node;

#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    Int,
    Float,
    Bool,
    Str,
    Void,
    /// C ABI boundary types.
    Int32,
    Float32,
    Ptr,
    CStr,
    /// The type of `NothingHabibi` itself.
    Nil,
    /// An empty `[]` before its element type is known.
    Opt(Box<Type>),
    List(Box<Type>),
    Task(Box<Type>),
    /// `{key: value}`; keys are int or text.
    Map(Box<Type>, Box<Type>),
    Rec(String),
}

impl Type {
    /// Values of managed types are reference counted pointers.
    pub fn managed(&self) -> bool {
        !matches!(
            self,
            Type::Int
                | Type::Float
                | Type::Bool
                | Type::Void
                | Type::Int32
                | Type::Float32
                | Type::Ptr
                | Type::CStr
        )
    }
    pub fn to_node(&self) -> Node {
        match self {
            Type::Int => Node::leaf("int"),
            Type::Float => Node::leaf("float"),
            Type::Bool => Node::leaf("bool"),
            Type::Str => Node::leaf("string"),
            Type::Void => Node::leaf("void"),
            Type::Int32 => Node::leaf("int32"),
            Type::Float32 => Node::leaf("float32"),
            Type::Ptr => Node::leaf("ptr"),
            Type::CStr => Node::leaf("cstr"),
            Type::Nil => Node::leaf("nil"),
            Type::Opt(t) => Node::tree("opt", vec![t.to_node()]),
            Type::List(t) => Node::tree("list", vec![t.to_node()]),
            Type::Task(t) => Node::tree("task", vec![t.to_node()]),
            Type::Map(k, v) => Node::tree("map", vec![k.to_node(), v.to_node()]),
            Type::Rec(n) => Node::tree("rec", vec![Node::sym(n)]),
        }
    }
    pub fn from_node(n: &Node) -> Type {
        let inner = || Box::new(Type::from_node(n.kid(0)));
        match n.tag() {
            "int" => Type::Int,
            "float" => Type::Float,
            "bool" => Type::Bool,
            "string" => Type::Str,
            "nil" => Type::Nil,
            "int32" => Type::Int32,
            "float32" => Type::Float32,
            "ptr" => Type::Ptr,
            "cstr" => Type::CStr,
            "opt" => Type::Opt(inner()),
            "list" => Type::List(inner()),
            "task" => Type::Task(inner()),
            "map" => Type::Map(
                Box::new(Type::from_node(n.kid(0))),
                Box::new(Type::from_node(n.kid(1))),
            ),
            "rec" => Type::Rec(n.kid(0).text().to_string()),
            _ => Type::Void,
        }
    }
    pub fn show(&self) -> String {
        match self {
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Bool => "bool".into(),
            Type::Str => "string".into(),
            Type::Void => "void".into(),
            Type::Int32 => "int32".into(),
            Type::Float32 => "float32".into(),
            Type::Ptr => "ptr".into(),
            Type::CStr => "cstring".into(),
            Type::Nil => "NothingHabibi".into(),
            Type::Opt(t) => format!("?{}", t.show()),
            Type::List(t) => format!("[{}]", t.show()),
            Type::Task(t) => format!("task of {}", t.show()),
            Type::Map(k, v) => format!("{{{}: {}}}", k.show(), v.show()),
            Type::Rec(n) => n.split('.').next().unwrap_or(n).to_string(),
        }
    }
}
