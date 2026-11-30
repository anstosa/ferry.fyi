//! Inert compile-only model of the html5ever 0.40.1 surface used by the adapter.
//! This fixture never tokenizes input and cannot produce a parsed document.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Deref;

// define one distinct string atom rather than collapsing parser name fields
macro_rules! string_atom {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, Hash, PartialEq)]
        pub struct $name(String);

        impl From<&str> for $name {
            // retain the supplied inert name bytes
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl Deref for $name {
            type Target = str;

            // expose the same string projection used by the adapter
            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }

        impl AsRef<str> for $name {
            // expose an ordinary borrowed string view
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

string_atom!(Prefix);
string_atom!(Namespace);
string_atom!(LocalName);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QualName {
    pub prefix: Option<Prefix>,
    pub ns: Namespace,
    pub local: LocalName,
}

impl QualName {
    // construct one qualified name with all fields kept distinct
    pub fn new(prefix: Option<Prefix>, ns: Namespace, local: LocalName) -> Self {
        Self { prefix, ns, local }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct ExpandedName<'a> {
    pub ns: &'a Namespace,
    pub local: &'a LocalName,
}

impl fmt::Debug for ExpandedName<'_> {
    // retain a bounded structural diagnostic for compile-time uses
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ExpandedName")
            .field("ns", self.ns)
            .field("local", self.local)
            .finish()
    }
}

pub mod tendril {
    use super::{Cow, Deref, PhantomData};

    pub mod fmt {
        pub trait Format {}

        #[derive(Clone, Debug, Eq, PartialEq)]
        pub enum UTF8 {}

        impl Format for UTF8 {}
    }

    pub trait Atomicity {}

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub enum NonAtomic {}

    impl Atomicity for NonAtomic {}

    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct Tendril<F, A = NonAtomic> {
        value: String,
        marker: PhantomData<(F, A)>,
    }

    pub type StrTendril = Tendril<fmt::UTF8, NonAtomic>;

    impl From<&str> for StrTendril {
        // retain the caller's inert unicode input
        fn from(value: &str) -> Self {
            Self {
                value: value.to_owned(),
                marker: PhantomData,
            }
        }
    }

    impl Deref for StrTendril {
        type Target = str;

        // expose the parser string as an immutable slice
        fn deref(&self) -> &Self::Target {
            &self.value
        }
    }

    impl AsRef<str> for StrTendril {
        // expose the parser string through its ordinary borrowed contract
        fn as_ref(&self) -> &str {
            &self.value
        }
    }

    pub mod stream {
        use super::{Atomicity, Cow, NonAtomic, Tendril, fmt};

        pub trait TendrilSink<F, A = NonAtomic>
        where
            F: fmt::Format,
            A: Atomicity,
        {
            // accept one inert value without promising parser behavior
            fn process(&mut self, input: Tendril<F, A>);

            // accept one inert diagnostic without promising parser behavior
            fn error(&mut self, description: Cow<'static, str>);

            type Output;

            // finish one inert sink
            fn finish(self) -> Self::Output;

            // exercise the same process-then-finish call shape as the public trait
            fn one<T>(mut self, input: T) -> Self::Output
            where
                Self: Sized,
                T: Into<Tendril<F, A>>,
            {
                self.process(input.into());
                self.finish()
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attribute {
    pub name: QualName,
    pub value: tendril::StrTendril,
}

pub mod tree_builder {
    use super::{Attribute, Cow, ExpandedName, LocalName, Namespace, QualName, fmt, tendril};

    pub enum NodeOrText<Handle> {
        AppendNode(Handle),
        AppendText(tendril::StrTendril),
    }

    pub use NodeOrText::{AppendNode, AppendText};

    #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
    pub enum QuirksMode {
        Quirks,
        LimitedQuirks,
        NoQuirks,
    }

    #[derive(Default)]
    #[non_exhaustive]
    pub struct ElementFlags {
        pub template: bool,
        pub mathml_annotation_xml_integration_point: bool,
        pub had_duplicate_attributes: bool,
    }

    pub trait ElemName: fmt::Debug {
        // project the namespace atom from an element name
        fn ns(&self) -> &Namespace;

        // project the local-name atom from an element name
        fn local_name(&self) -> &LocalName;

        // construct the borrowed expanded-name view
        fn expanded(&self) -> ExpandedName<'_> {
            ExpandedName {
                ns: self.ns(),
                local: self.local_name(),
            }
        }
    }

    impl ElemName for &QualName {
        // borrow the namespace directly from the qualified name
        fn ns(&self) -> &Namespace {
            &self.ns
        }

        // borrow the local atom directly from the qualified name
        fn local_name(&self) -> &LocalName {
            &self.local
        }
    }

    pub trait TreeSink {
        type Handle: Clone;
        type Output;
        type ElemName<'a>: ElemName
        where
            Self: 'a;

        // consume the inert sink after a hypothetical parse
        fn finish(self) -> Self::Output;

        // record one parser diagnostic
        fn parse_error(&self, message: Cow<'static, str>);

        // obtain the document handle
        fn get_document(&self) -> Self::Handle;

        // borrow one element's exact native name
        fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a>;

        // create an element handle from parser-owned values
        fn create_element(
            &self,
            name: QualName,
            attrs: Vec<Attribute>,
            flags: ElementFlags,
        ) -> Self::Handle;

        // create one inert comment handle
        fn create_comment(&self, text: tendril::StrTendril) -> Self::Handle;

        // create one inert processing-instruction handle
        fn create_pi(&self, target: tendril::StrTendril, data: tendril::StrTendril)
        -> Self::Handle;

        // append one parser-selected item
        fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>);

        // append through the parser's foster-parent destination choice
        fn append_based_on_parent_node(
            &self,
            element: &Self::Handle,
            previous: &Self::Handle,
            child: NodeOrText<Self::Handle>,
        );

        // retain the document's opaque doctype callback
        fn append_doctype_to_document(
            &self,
            name: tendril::StrTendril,
            public_id: tendril::StrTendril,
            system_id: tendril::StrTendril,
        );

        // expose the upstream optional callback without behavior
        fn mark_script_already_started(&self, _node: &Self::Handle) {}

        // expose the upstream optional stack callback without behavior
        fn pop(&self, _node: &Self::Handle) {}

        // obtain an element's separate template-contents handle
        fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle;

        // compare stable parser handle identities
        fn same_node(&self, left: &Self::Handle, right: &Self::Handle) -> bool;

        // retain the parser-reported compatibility mode
        fn set_quirks_mode(&self, mode: QuirksMode);

        // insert one parser-selected item before a sibling
        fn append_before_sibling(&self, sibling: &Self::Handle, item: NodeOrText<Self::Handle>);

        // merge only parser-selected missing attributes
        fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<Attribute>);

        // expose the upstream optional form callback without behavior
        fn associate_with_form(
            &self,
            _target: &Self::Handle,
            _form: &Self::Handle,
            _nodes: (&Self::Handle, Option<&Self::Handle>),
        ) {
        }

        // detach one parser-selected node
        fn remove_from_parent(&self, target: &Self::Handle);

        // move all children to another parser-selected parent
        fn reparent_children(&self, node: &Self::Handle, parent: &Self::Handle);

        // report the retained integration-point flag
        fn is_mathml_annotation_xml_integration_point(&self, _handle: &Self::Handle) -> bool {
            false
        }

        // expose the upstream optional line callback without behavior
        fn set_current_line(&self, _line_number: u64) {}

        // preserve the exact public default for declarative shadow roots
        fn allow_declarative_shadow_roots(&self, _intended_parent: &Self::Handle) -> bool {
            true
        }

        // expose the optional attachment callback without behavior
        fn attach_declarative_shadow(
            &self,
            _location: &Self::Handle,
            _template: &Self::Handle,
            _attrs: &[Attribute],
        ) -> bool {
            false
        }

        // expose the optional selected-content callback without behavior
        fn maybe_clone_an_option_into_selectedcontent(&self, _option: &Self::Handle) {}
    }

    #[derive(Clone, Copy)]
    pub struct TreeBuilderOpts {
        pub exact_errors: bool,
        pub scripting_enabled: bool,
        pub iframe_srcdoc: bool,
        pub drop_doctype: bool,
        pub quirks_mode: QuirksMode,
    }

    impl Default for TreeBuilderOpts {
        // reproduce only the upstream option defaults used by struct update syntax
        fn default() -> Self {
            Self {
                exact_errors: false,
                scripting_enabled: true,
                iframe_srcdoc: false,
                drop_doctype: false,
                quirks_mode: QuirksMode::NoQuirks,
            }
        }
    }
}

pub mod tokenizer {
    pub mod states {
        #[derive(Clone)]
        pub enum State {
            Data,
        }
    }

    #[derive(Clone)]
    pub struct TokenizerOpts {
        pub exact_errors: bool,
        pub discard_bom: bool,
        pub profile: bool,
        pub initial_state: Option<states::State>,
        pub last_start_tag_name: Option<String>,
    }

    impl Default for TokenizerOpts {
        // reproduce only the upstream option defaults used by struct update syntax
        fn default() -> Self {
            Self {
                exact_errors: false,
                discard_bom: true,
                profile: false,
                initial_state: None,
                last_start_tag_name: None,
            }
        }
    }
}

#[derive(Clone, Default)]
pub struct ParseOpts {
    pub tokenizer: tokenizer::TokenizerOpts,
    pub tree_builder: tree_builder::TreeBuilderOpts,
}

pub struct Parser<Sink>
where
    Sink: tree_builder::TreeSink,
{
    sink: Sink,
    options: ParseOpts,
}

// retain one sink and option set without attempting any tokenization
pub fn parse_document<Sink>(sink: Sink, options: ParseOpts) -> Parser<Sink>
where
    Sink: tree_builder::TreeSink,
{
    Parser { sink, options }
}

impl<Sink> tendril::stream::TendrilSink<tendril::fmt::UTF8> for Parser<Sink>
where
    Sink: tree_builder::TreeSink,
{
    // fail closed because this model has no tokenizer or tree builder
    fn process(&mut self, _input: tendril::StrTendril) {
        let _ = (&self.sink, &self.options);
        panic!("compile-only html5ever interface model cannot parse input");
    }

    // fail closed because this model cannot report real parser diagnostics
    fn error(&mut self, _description: Cow<'static, str>) {
        panic!("compile-only html5ever interface model cannot report parser errors");
    }

    type Output = Sink::Output;

    // fail closed instead of returning an unparsed sink as a successful tree
    fn finish(self) -> Self::Output {
        panic!("compile-only html5ever interface model cannot finish parsing");
    }
}
