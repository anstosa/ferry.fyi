//! One private tree per synchronous parser pass. No parser or provider is wired here.

#[cfg(not(panic = "unwind"))]
compile_error!("the HTML callback boundary requires panic=unwind");

use std::cell::{OnceCell, RefCell};
use std::panic::{self, AssertUnwindSafe, UnwindSafe};
use std::sync::Arc;

#[path = "html_tree_storage.rs"]
pub mod storage;
use storage::{AttributeView, ElementFlags, Item, NodeId, QualifiedName, Tree, TreeError};

#[path = "html_parse_handles.rs"]
mod handles;
pub use handles::{HandleCallbacks, HandleItem, ParserHandle, ParserName};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuildError {
    Storage(TreeError),
    CancellationIntercepted(TreeError),
}

// carry an unforgeable pass-local identity and the first cause
struct PassStop(Arc<TreeError>);

pub struct ParsePass {
    tree: RefCell<Tree>,
    stopped: OnceCell<Arc<TreeError>>,
}

impl ParsePass {
    // expose pass-checked handles instead of caller-supplied indices
    pub fn handles<N: ParserName>(&self) -> HandleCallbacks<'_, N> {
        HandleCallbacks::new(self)
    }

    // obtain the document handle without exposing owned tree storage
    fn document(&self) -> NodeId {
        self.read(|tree| Ok(tree.document()))
    }

    // create a parser-named element and any associated template contents
    fn create_element<A: AttributeView>(
        &self,
        name: QualifiedName<'_>,
        attrs: &[A],
        flags: ElementFlags,
    ) -> NodeId {
        self.change(|tree| tree.create_named_element_from(name, attrs, flags))
    }

    // retain an opaque leaf handle
    fn create_leaf(&self) -> NodeId {
        self.change(Tree::create_leaf)
    }

    // return only a real template root
    fn template_contents(&self, element: NodeId) -> NodeId {
        self.read(|tree| {
            tree.template_contents(element)?
                .ok_or(TreeError::MissingElementData)
        })
    }

    // keep the parser's creation flags available by handle
    fn element_flags(&self, element: NodeId) -> ElementFlags {
        self.read(|tree| tree.element_flags(element))
    }

    // append after the parent's current tail
    fn append(&self, parent: NodeId, item: Item<'_>) {
        self.change(|tree| tree.append(parent, item).map(|_| ()));
    }

    // insert before a real attached sibling
    fn insert_before(&self, sibling: NodeId, item: Item<'_>) {
        self.change(|tree| tree.insert_before(sibling, item).map(|_| ()));
    }

    // select the foster destination from the anchor's live attachment
    fn append_based_on_parent_node(&self, element: NodeId, previous: NodeId, item: Item<'_>) {
        self.change(|tree| {
            tree.append_based_on_parent_node(element, previous, item)
                .map(|_| ())
        });
    }

    // unlink one node without losing its handle
    fn detach(&self, node: NodeId) {
        self.change(|tree| tree.detach(node));
    }

    // move an ordered child list as one callback
    fn reparent_children(&self, from: NodeId, to: NodeId) {
        self.change(|tree| tree.reparent_children(from, to));
    }

    // merge only attributes absent at callback entry
    fn add_attrs_if_missing<A: AttributeView>(&self, element: NodeId, attrs: &[A]) {
        self.change(|tree| tree.add_attrs_if_missing_from(element, attrs));
    }

    // expose an infallible write shape only inside the private driver boundary
    fn change<T>(&self, change: impl FnOnce(&mut Tree) -> Result<T, TreeError>) -> T {
        self.require_running();
        let result = change(&mut self.tree.borrow_mut());
        self.callback_result(result)
    }

    // reject invalid reads through the same terminal callback path
    fn read<T>(&self, read: impl FnOnce(&Tree) -> Result<T, TreeError>) -> T {
        self.require_running();
        let result = read(&self.tree.borrow());
        self.callback_result(result)
    }

    // prevent any further tree access if the driver intercepted cancellation
    fn require_running(&self) {
        // do not enter the next callback body once an error is recorded
        if let Some(cause) = self.stopped.get() {
            self.stop(**cause);
        }
    }

    // translate only real storage results at the infallible callback edge
    fn callback_result<T>(&self, result: Result<T, TreeError>) -> T {
        // ordinary storage still reports errors through Result
        match result {
            Ok(value) => value,
            Err(cause) => self.stop(cause),
        }
    }

    // leave the infallible trait without returning an invalid node or value
    fn stop(&self, cause: TreeError) -> ! {
        let cause = self.stopped.get_or_init(|| Arc::new(cause));
        // Rust's resume_unwind preserves the private payload without a panic hook
        panic::resume_unwind(Box::new(PassStop(Arc::clone(cause))));
    }
}

// publish only when the entire driver including finish returns cleanly
pub fn build(tree: Tree, driver: impl FnOnce(&ParsePass) + UnwindSafe) -> Result<Tree, BuildError> {
    let pass = ParsePass {
        tree: RefCell::new(tree),
        stopped: OnceCell::new(),
    };
    // only the private pass crosses the unwind-safety assertion
    // it is dropped on error and never reused after an interrupted mutation
    let boundary = AssertUnwindSafe(&pass);
    let completion = panic::catch_unwind(move || driver(*boundary));
    // accept only a normal return with no recorded failure
    match completion {
        Ok(()) => match pass.stopped.get() {
            Some(cause) => Err(BuildError::CancellationIntercepted(**cause)),
            None => Ok(pass.tree.into_inner()),
        },
        Err(payload) => {
            // a nested pass or unrelated panic retains its original payload
            if let Some(cause) = pass.stopped.get()
                && payload
                    .downcast_ref::<PassStop>()
                    .is_some_and(|signal| Arc::ptr_eq(cause, &signal.0))
            {
                return Err(BuildError::Storage(**cause));
            }
            panic::resume_unwind(payload);
        }
    }
}

#[cfg(test)]
#[path = "html_parse_publication_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "html_parse_handles_tests.rs"]
mod handle_tests;

#[cfg(test)]
#[path = "html_parse_document_tests.rs"]
mod document_tests;
