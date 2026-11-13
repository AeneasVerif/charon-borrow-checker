//! A borrow-checker based on a flow-dependent type system.
//!
//! This type system expresses loans, borrows, and moved-out places as types. An operation like
//! taking a borrow changes the type of the place to now have a loan type there, liked with the
//! output reference by a lifetime. This type system is flow-dependent, which means that each local
//! can have a different type at each program point.
//!
//! The type system gives us the rules about how these types behave. The role of our borrow-checker
//! is to do type inference: we have to infer a type for each local at each program point, as well
//! as the outlives relationships between the various lifetimes involved.
//!
//! We are free to pick any types/outlives, as long as the choice is allowed by the type system.
//! Our borrow-checker is structured lazily: if the type system says e.g. "if X, then T <= U", and
//! we need `T <= U` to hold to execute a statement, we just add the `X` constraint to our
//! environment.
//!
//! The core operation of this type system is subtyping. Is it written "T <= U" and is involved in
//! most of the operations. So the most soudness-sensitive part of our borrow-checker is the
//! subtype checker, over in the [`flow_type_check`] module. Most of the implementation can be
//! treated as an untrusted oracle that chooses some types and relationships, but the subtype
//! computation must be correct for our inferred types to be type-correct. The other
//! soudness-sensitive bit is the type computations like `type_of_rvalue`.
//!
//! Today's implementation is structured like an abstract interpreter: we execute individual
//! statements and update join states until they all converge. This is done lazily: we only
//! re-execute a statement if its entry state changed. At the end, we do a final pass that also
//! records state changes and raises any errors.
// TODO:
// - any other unsoundnesses?
use derive_generic_visitor::*;
use itertools::Itertools;
use petgraph::graphmap::DiGraphMap;
use petgraph::visit::{DfsPostOrder, Walker};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::mem;
use std::ops::{Deref, DerefMut};

use crate::formatter::{AstFormatter, FmtCtx, IntoFormatter};
use crate::pretty::FmtWithCtx;
use crate::transform::{TransformCtx, ctx::TransformPass};
use crate::ullbc_ast::*;
use crate::utils::transitive_graph::{Relation, TransitiveGraph};

mod flow_type_check;
use flow_type_check::{NormalizationCtx, TypecheckCtx};

fn error_on_erased_regions(value: &impl AstVisitable) -> Result<(), Error> {
    struct CheckRegions;
    impl Visitor for CheckRegions {
        type Break = Error;
    }
    impl VisitAst for CheckRegions {
        fn visit_region(&mut self, region: &Region) -> ControlFlow<Error> {
            if region.is_erased() {
                Break(Error::borrow_check("erased lifetime"))
            } else {
                self.visit_inner(region)
            }
        }
    }
    CheckRegions.visit(value).continue_ok()
}

pub struct Transform;
impl TransformPass for Transform {
    fn should_run(&self, options: &crate::options::TranslateOptions) -> bool {
        options.charon_borrow_check
    }
    fn transform_ctx(&self, ctx: &mut TransformCtx) {
        // All lifetimes in globals are static.
        for global in &mut ctx.translated.global_decls {
            global.ty = global.ty.clone().replace_erased_regions(|| Region::Static);
        }
        for fun in &mut ctx.translated.fun_decls {
            if let FunSource::GlobalInitializer(global_ref) = &fun.src {
                fun.signature.output = ctx.translated.global_decls[global_ref.id]
                    .ty
                    .clone()
                    .substitute(&global_ref.generics);
            }
        }

        let closures: SeqHashMap<FunDeclId, ClosureBorrowCheckInfo> = ctx
            .translated
            .type_decls
            .iter()
            .filter_map(|tdecl| {
                let TypeSource::Closure { info } = &tdecl.src else {
                    return None;
                };
                let impls = [
                    Some(info.fn_once_impl.skip_binder.id),
                    info.fn_mut_impl.as_ref().map(|r| r.skip_binder.id),
                    info.fn_impl.as_ref().map(|r| r.skip_binder.id),
                ]
                .into_iter()
                .flatten()
                .collect_vec();
                // We may infer relationships between the regions declared in the closure ADT.
                let regions: SeqHashSet<_> = tdecl
                    .generics
                    .identity_args()
                    .regions
                    .into_iter()
                    .chain([Region::Static])
                    .collect();
                Some((
                    info.closure_body.id,
                    ClosureBorrowCheckInfo { impls, regions },
                ))
            })
            .collect();

        // Borrow-check closures first.
        let fun_order = {
            // Closures have incomplete information: we must infer some outlives relationships between
            // the lifetimes of their ADT before they get used. We construct a dependency graph in
            // order to borrow-check each closure before its parent, which may itself be a closure.
            let mut closure_dependencies = DiGraphMap::<FunDeclId, ()>::new();
            for id in closures.keys().copied() {
                let Some(fun) = ctx.translated.fun_decls.get(id) else {
                    continue;
                };
                fun.body.dyn_visit(|type_ref: &TypeDeclRef| {
                    if let Some(TypeDecl {
                        src: TypeSource::Closure { info },
                        ..
                    }) = ctx.translated.type_decls.get(type_ref.id)
                    {
                        closure_dependencies.add_edge(id, info.closure_body.id, ());
                    }
                });
                fun.body.dyn_visit(|dependency: &FunDeclId| {
                    if closures.contains_key(dependency) {
                        closure_dependencies.add_edge(id, *dependency, ());
                    }
                });
            }

            let mut dfs = DfsPostOrder::empty(&closure_dependencies);
            dfs.stack = closures.keys().copied().collect();
            (&mut dfs)
                .iter(&closure_dependencies)
                .chain(
                    ctx.translated
                        .fun_decls
                        .all_indices()
                        .filter(|id| !closures.contains_key(id)),
                )
                .collect_vec()
        };

        for id in fun_order {
            let Some(fun) = ctx.translated.fun_decls.get_mut(id) else {
                continue;
            };
            if !fun.body.is_unstructured() {
                continue;
            }

            let span = fun.item_meta.span;
            let fun_generics = fun.generics.clone();
            let is_global_initializer = matches!(fun.src, FunSource::GlobalInitializer(_));
            let expected_success = fun
                .item_meta
                .attr_info
                .attributes
                .iter()
                .find_map(|attr| match attr {
                    Attribute::BorrowCheck { does_pass, .. } => Some(*does_pass),
                    _ => None,
                })
                .unwrap_or(true);

            let mut signature = fun.signature.as_ref().clone();
            let mut fun_body = mem::replace(&mut fun.body, Body::Opaque);
            let body = fun_body.as_unstructured_mut().unwrap();

            let result = (|| -> Result<_, Error> {
                // Erased lifetimes are missing information; we can't soundly borrow-check such a function.
                error_on_erased_regions(&fun_generics)?;
                error_on_erased_regions(&signature)?;
                set_static_regions_in_constants(body);

                // Normalize the signature and body before importing their types into the checker.
                let mut normalization_ctx = NormalizationCtx {
                    krate: &ctx.translated,
                    generics: &fun_generics,
                };
                let mut normalizer = normalization_ctx.typecheck(span);
                let _ = normalizer.normalize(&mut signature);
                let _ = normalizer.normalize(body);

                assert_eq!(body.locals.arg_count, signature.inputs.len());
                // Signature types constrain the return local and argument locals too.
                for (local, ty) in body
                    .locals
                    .locals
                    .iter_mut()
                    .zip(std::iter::once(&signature.output).chain(&signature.inputs))
                {
                    local.borrowck_constraints.push(PlaceTypeConstraint {
                        place: Place::new(local.index, local.ty.clone()),
                        ty: ty.clone(),
                        variance: Variance::Covariant,
                    });
                }
                let (start_state, return_state, panic_state, signature_outlives) =
                    State::new(&fun_generics, &signature, &body.locals);

                let is_join_block = {
                    let mut predecessors = body.body.map_ref(|_| 0usize);
                    for block in &body.body {
                        for target in block.targets() {
                            predecessors[target] += 1;
                        }
                    }
                    predecessors.map(|count| count > 1)
                };

                let fmt_ctx = ctx.into_fmt();
                let fmt_ctx = fmt_ctx.set_generics(&fun_generics);
                let fmt_ctx = fmt_ctx.set_locals(&body.locals);
                let original_body_region_count = body.bound_body_regions;
                let body_ctx = BodyCtxt {
                    ctx,
                    fmt_ctx: &fmt_ctx,
                    locals: &body.locals,
                    item_generics: &fun_generics,
                    bound_body_regions: Cell::from_mut(&mut body.bound_body_regions),
                    original_body_region_count,
                    join_states: RefCell::new(SeqHashMap::new()),
                    is_join_block,
                    block_kinds: body.body.map_ref(|block| block.kind),
                    signature_outlives,
                    is_global_initializer,
                    return_state,
                    panic_state,
                };

                // Insert argument types into the initial state.
                let mut initial = BorrowCheckCtxt::new(
                    &body_ctx,
                    start_state,
                    BorrowckPhase::Infer,
                    VecCursor::owned(),
                );
                for (i, ty) in signature.inputs.iter().cloned().enumerate() {
                    let local_id = LocalId::new(i + 1);
                    let local = body.locals.place_for_var(local_id);
                    initial.update_place_type(span, &local, ty)?;
                    initial.state.initialized_locals[local_id] = true;
                }
                for local in &body.locals.locals {
                    for constraint in &local.borrowck_constraints {
                        initial.check_wf(local.span, &constraint.ty)?;
                    }
                }
                let start_state = initial.state;

                // Run the inference logic to determine the state at each join point. We discard
                // any errors and let validation report them nicely.
                let _ = body_ctx.infer_join_states(&body.body, start_state.clone());

                // Use the inferred join states to run a final time over the body, adding borrowck
                // statements as a trace and checking for consistency of the chosen join states.
                let closure_constrainable_regions = closures.get(&id).map(|info| &info.regions);
                let new_outlives = body_ctx.validate(
                    &mut body.body,
                    start_state,
                    closure_constrainable_regions,
                )?;

                deduplicate_borrowck_statements(body);
                body.bound_body_regions = renumber_body_regions(body);
                Ok(new_outlives)
            })()
            .inspect_err(|err| {
                body.body[START_BLOCK_ID]
                    .statements
                    .insert(0, err.to_statement(span));
            });

            if let Ok(new_outlives) = &result
                && let Some(closure) = closures.get(&id)
            {
                let new_outlives = new_outlives
                    .iter()
                    .cloned()
                    .map(RegionBinder::empty)
                    .collect_vec();
                for &impl_id in &closure.impls {
                    if let Some(timpl) = ctx.translated.trait_impls.get_mut(impl_id) {
                        timpl.generics.outlives.extend(new_outlives.iter().cloned());
                        // Method declarations have the impl generics as a prefix, so we can keep
                        // the same region ids.
                        for method in &timpl.methods {
                            let method_id = method.skip_binder.id;
                            if let Some(method) = ctx.translated.fun_decls.get_mut(method_id) {
                                method
                                    .generics
                                    .outlives
                                    .extend(new_outlives.iter().cloned());
                            }
                        }
                    }
                }
            }

            let Some(fun) = ctx.translated.fun_decls.get_mut(id) else {
                unreachable!()
            };
            fun.body = fun_body;

            let is_local = fun.item_meta.is_local;
            ctx.with_def_id(id, is_local, span, |ctx| match (result, expected_success) {
                (Ok(_), false) => {
                    crate::register_error!(
                        ctx,
                        span,
                        "borrow checking unexpectedly succeeded despite \
                                 `#[charon::borrow_check(..., does_fail)]`"
                    );
                }
                (Err(err), true) => {
                    crate::register_error!(
                        ctx,
                        span,
                        "borrow checking unexpectedly failed: {err:?}"
                    );
                }
                (Ok(_), true) | (Err(_), false) => {}
            });
        }
    }
}

struct ClosureBorrowCheckInfo {
    impls: Vec<TraitImplId>,
    regions: SeqHashSet<Region>,
}

/// References stored in constants have static lifetimes.
fn set_static_regions_in_constants(body: &mut ExprBody) {
    #[derive(Visitor)]
    struct SetStaticRegions {
        inside_constant: bool,
    }
    impl VisitAstMut for SetStaticRegions {
        fn visit_global_decl_ref(&mut self, _: &mut GlobalDeclRef) -> ControlFlow<Self::Break> {
            // The constant's generic arguments need not outlive its value. In particular, a
            // promoted constant inherits its parent's parameters and outlives bounds.
            ControlFlow::Continue(())
        }
        fn enter_region(&mut self, region: &mut Region) {
            if self.inside_constant && region.is_body() {
                *region = Region::Static;
            }
        }
        fn visit_constant_expr(&mut self, x: &mut ConstantExpr) -> ControlFlow<Self::Break> {
            let inside_constant = !matches!(x.kind(), ConstantExprKind::FnDef(_));
            let old = mem::replace(&mut self.inside_constant, inside_constant);
            let ret = self.visit_inner(x);
            self.inside_constant = old;
            ret
        }
        fn visit_place(&mut self, x: &mut Place) -> ControlFlow<Self::Break> {
            if x.global_base().is_some() {
                let old = mem::replace(&mut self.inside_constant, true);
                let ret = self.visit_inner(x);
                self.inside_constant = old;
                ret
            } else {
                self.visit_inner(x)
            }
        }
    }
    SetStaticRegions {
        inside_constant: false,
    }
    .visit(body);
}

#[derive(Debug, Clone)]
pub enum Error {
    Missing(ItemId),
    MalformedInput(String),
    Unsupported(String),
    BorrowCheck(String),
}

trait ResultExt<T> {
    fn ignore_missing(self, default: T) -> Self;
}

impl<T> ResultExt<T> for Result<T, Error> {
    fn ignore_missing(self, default: T) -> Self {
        match self {
            Err(Error::Missing(_)) => Ok(default),
            result => result,
        }
    }
}

impl From<ProjectError> for Error {
    fn from(err: ProjectError) -> Self {
        match err {
            ProjectError::ProjectMovedOut => Self::borrow_check("cannot project a moved-out value"),
            ProjectError::ProjectBottom => Self::borrow_check("cannot project a bottom"),
            ProjectError::ProjectMutLoan => {
                Self::borrow_check("cannot project into a mutable loan")
            }
            ProjectError::InactiveVariant => {
                Self::borrow_check("cannot access a field of an inactive enum variant")
            }
            ProjectError::UnknownIndexOverride => {
                Self::malformed("cannot index into an array or slice override")
            }
            ProjectError::MissingItem
            | ProjectError::InvalidProjection
            | ProjectError::CannotMutate => Self::malformed("invalid projection"),
        }
    }
}

impl Error {
    fn malformed(msg: impl Into<String>) -> Self {
        Self::MalformedInput(msg.into())
    }

    fn unsupported(msg: impl Into<String>) -> Self {
        Self::Unsupported(msg.into())
    }

    fn borrow_check(msg: impl Into<String>) -> Self {
        Self::BorrowCheck(msg.into())
    }

    fn to_statement(&self, span: Span) -> Statement {
        let mut st = Statement::new(span, StatementKind::Nop);
        st.comments_before.push(format!("error: {self:?}"));
        st
    }
}

fn result_to_flow<T, E>(res: Result<T, E>) -> ControlFlow<E, T> {
    match res {
        Ok(val) => Continue(val),
        Err(err) => ControlFlow::Break(err),
    }
}

enum MutCow<'a, T> {
    Borrowed(&'a mut T),
    Owned(T),
}

impl<T> Deref for MutCow<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
        }
    }
}

impl<T> DerefMut for MutCow<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
        }
    }
}

/// Cursor into a `Vec<T>`. Points to a given location in the vec and allows inserting elements
/// there, as well as moving forward.
struct VecCursor<'a, T> {
    /// The target vector.
    vec: MutCow<'a, Vec<T>>,
    /// The remaining elements.
    tail: <Vec<T> as IntoIterator>::IntoIter,
}

impl<'a, T> VecCursor<'a, T> {
    fn new(vec: &'a mut Vec<T>) -> Self {
        let tail = mem::take(vec).into_iter();
        Self {
            vec: MutCow::Borrowed(vec),
            tail,
        }
    }

    fn owned() -> Self {
        Self {
            vec: MutCow::Owned(Vec::new()),
            tail: Vec::new().into_iter(),
        }
    }

    fn next(&mut self) -> Option<T> {
        self.tail.next()
    }

    fn push(&mut self, value: T) {
        self.vec.push(value);
    }

    fn extend(&mut self, values: impl IntoIterator<Item = T>) {
        self.vec.extend(values);
    }

    fn take(mut self) -> Vec<T> {
        self.vec.extend(self.tail.by_ref());
        mem::take(&mut *self.vec)
    }
}

impl<T> Drop for VecCursor<'_, T> {
    fn drop(&mut self) {
        self.vec.extend(self.tail.by_ref());
    }
}

mod place_access {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) enum PlaceAccess {
        Copy,
        Move,
        Borrow(Region, BorrowKind),
        RawBorrow(RefKind),
        /// Match on the discriminant of this place.
        Match,
        /// Read the discriminant or length of this place.
        ReadDiscriminant,
        /// Write to this place, e.g. an assignment or call destination.
        Write,
        /// Write the discriminant of this place.
        WriteDiscriminant,
        /// Drop this place.
        Drop,
        /// End the storage for this place.
        StorageDead,
        /// Mention this place without accessing its value.
        Mention,
    }

    impl PlaceAccess {
        pub fn is_input(&self) -> bool {
            !matches!(self, PlaceAccess::Write | PlaceAccess::WriteDiscriminant)
        }
    }

    pub(super) struct AccessedPlacesVisitor<'a, F, E> {
        locals: &'a Locals,
        f: &'a mut F,
        access: Option<PlaceAccess>,
        _error: std::marker::PhantomData<fn() -> E>,
    }

    impl<F, E> Visitor for AccessedPlacesVisitor<'_, F, E> {
        type Break = E;
    }

    impl<F, E> AccessedPlacesVisitor<'_, F, E>
    where
        F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
    {
        fn visit_with_access<T: BodyVisitable>(
            &mut self,
            access: PlaceAccess,
            x: &mut T,
        ) -> ControlFlow<E> {
            let old_access = self.access.replace(access);
            self.visit(x)?;
            self.access = old_access;
            Continue(())
        }

        fn visit_without_access<T: BodyVisitable>(&mut self, x: &mut T) -> ControlFlow<E> {
            let old_access = self.access.take();
            self.visit(x)?;
            self.access = old_access;
            Continue(())
        }
    }

    impl<F, E> VisitBodyMut for AccessedPlacesVisitor<'_, F, E>
    where
        F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
    {
        fn visit_call(&mut self, call: &mut Call) -> ControlFlow<E> {
            self.visit(&mut call.func)?;
            for arg in &mut call.args {
                self.visit(arg)?;
            }
            Continue(())
        }

        fn visit_rvalue(&mut self, x: &mut Rvalue) -> ControlFlow<E> {
            match x {
                Rvalue::Ref {
                    place,
                    kind,
                    lifetime,
                    ptr_metadata,
                } => {
                    self.visit_with_access(PlaceAccess::Borrow(lifetime.clone(), *kind), place)?;
                    self.visit_without_access(ptr_metadata)?;
                }
                Rvalue::RawPtr {
                    place,
                    kind,
                    ptr_metadata,
                } => {
                    self.visit_with_access(PlaceAccess::RawBorrow(*kind), place)?;
                    self.visit_without_access(ptr_metadata)?;
                }
                Rvalue::Discriminant(place) => {
                    self.visit_with_access(PlaceAccess::ReadDiscriminant, place)?;
                }
                Rvalue::Use(..)
                | Rvalue::BinaryOp(..)
                | Rvalue::UnaryOp(..)
                | Rvalue::NullaryOp(..)
                | Rvalue::Aggregate(..)
                | Rvalue::Repeat { .. } => self.visit_inner(x)?,
            }
            Continue(())
        }

        fn visit_operand(&mut self, operand: &mut Operand) -> ControlFlow<E> {
            match operand {
                Operand::Copy(place, _) | Operand::Read(place) => {
                    self.visit_with_access(PlaceAccess::Copy, place)
                }
                Operand::Move(place) => self.visit_with_access(PlaceAccess::Move, place),
                Operand::Const(_) => self.visit_inner(operand),
            }
        }

        fn visit_place(&mut self, mut place: &mut Place) -> ControlFlow<E> {
            let access = self
                .access
                .clone()
                .unwrap_or_else(|| panic!("visited place without access: {place:?}"));
            result_to_flow((self.f)(place, access))?;
            // Don't visit the subplaces.
            while let PlaceKind::Projection(subplace, proj) = &mut place.kind {
                self.visit_without_access(proj)?;
                place = subplace;
            }
            Continue(())
        }
    }

    pub(super) trait VisitBorrowckPlaces {
        fn visit_borrowck_places<F, E>(
            &mut self,
            visitor: &mut AccessedPlacesVisitor<'_, F, E>,
        ) -> ControlFlow<E>
        where
            F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>;

        /// Visit the places mentioned in this value, along with the kind of access each is under.
        fn visit_accessed_places<E>(
            &mut self,
            locals: &Locals,
            mut f: impl FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        ) -> Result<(), E> {
            let mut visitor = AccessedPlacesVisitor {
                locals,
                f: &mut f,
                access: None,
                _error: std::marker::PhantomData,
            };
            self.visit_borrowck_places(&mut visitor).continue_ok()
        }

        fn visit_input_places<E>(
            &mut self,
            locals: &Locals,
            mut f: impl FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        ) -> Result<(), E> {
            self.visit_accessed_places(locals, |p, access| {
                if access.is_input() {
                    f(p, access)
                } else {
                    Ok(())
                }
            })
        }
        fn visit_output_places<E>(
            &mut self,
            locals: &Locals,
            mut f: impl FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        ) -> Result<(), E> {
            self.visit_accessed_places(locals, |p, access| {
                if !access.is_input() {
                    f(p, access)
                } else {
                    Ok(())
                }
            })
        }
    }

    macro_rules! impl_visit_borrowck_places {
        ($($ty:ty),* $(,)?) => {
            $(
                impl VisitBorrowckPlaces for $ty {
                    fn visit_borrowck_places<F, E>(
                        &mut self,
                        visitor: &mut AccessedPlacesVisitor<'_, F, E>,
                    ) -> ControlFlow<E>
                    where
                        F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
                    {
                        visitor.visit(self)
                    }
                }
            )*
        };
    }

    impl_visit_borrowck_places!(Rvalue, Operand, Call, Assert);

    impl VisitBorrowckPlaces for StatementKind {
        fn visit_borrowck_places<F, E>(
            &mut self,
            visitor: &mut AccessedPlacesVisitor<'_, F, E>,
        ) -> ControlFlow<E>
        where
            F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        {
            match self {
                Self::Assign(place, rvalue) => {
                    visitor.visit(rvalue)?;
                    visitor.visit_with_access(PlaceAccess::Write, place)?;
                }
                Self::SetDiscriminant(place, _) => {
                    visitor.visit_with_access(PlaceAccess::WriteDiscriminant, place)?;
                }
                Self::StorageDead(local_id) => {
                    let mut place = visitor.locals.place_for_var(*local_id);
                    visitor.visit_with_access(PlaceAccess::StorageDead, &mut place)?;
                }
                Self::PlaceMention(place) => {
                    visitor.visit_with_access(PlaceAccess::Mention, place)?;
                }
                Self::Borrowck(BorrowckStatement::FakeRead(place)) => {
                    visitor.visit_with_access(PlaceAccess::Copy, place)?;
                }
                Self::Borrowck(BorrowckStatement::SetType(PlaceTypeConstraint {
                    place, ..
                })) => {
                    visitor.visit_with_access(PlaceAccess::Mention, place)?;
                }
                Self::Assert { assert, .. } => visitor.visit(assert)?,
                Self::StorageLive(_) | Self::Borrowck(_) | Self::Nop => {}
            }
            Continue(())
        }
    }

    impl VisitBorrowckPlaces for TerminatorKind {
        fn visit_borrowck_places<F, E>(
            &mut self,
            visitor: &mut AccessedPlacesVisitor<'_, F, E>,
        ) -> ControlFlow<E>
        where
            F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        {
            match self {
                Self::Call { call, dest, .. } => {
                    visitor.visit(call)?;
                    visitor.visit_with_access(PlaceAccess::Write, dest)?;
                }
                Self::Drop { place, .. } | Self::DropEmptyBox { place, .. } => {
                    visitor.visit_with_access(PlaceAccess::Drop, place)?;
                }
                Self::Assert { assert, .. } => visitor.visit(assert)?,
                Self::Switch { data, .. } => match &mut data.scrutinee {
                    SwitchScrutinee::Value(operand) => visitor.visit(operand)?,
                    SwitchScrutinee::Discriminant(place) => {
                        visitor.visit_with_access(PlaceAccess::Match, place)?;
                    }
                },
                Self::Goto { .. }
                | Self::Return
                | Self::Panic { .. }
                | Self::UnwindTerminate
                | Self::UndefinedBehavior
                | Self::UnwindResume
                | Self::InlineAsm { .. } => {}
            }
            Continue(())
        }
    }

    impl VisitBorrowckPlaces for Statement {
        fn visit_borrowck_places<F, E>(
            &mut self,
            visitor: &mut AccessedPlacesVisitor<'_, F, E>,
        ) -> ControlFlow<E>
        where
            F: FnMut(&mut Place, PlaceAccess) -> Result<(), E>,
        {
            self.kind.visit_borrowck_places(visitor)
        }
    }
}

use place_access::{PlaceAccess, VisitBorrowckPlaces};

use borrowck_state::{State, StateSnapshot};
mod borrowck_state {
    use super::*;

    /// The main rules are:
    /// - we can end a borrow if its current type is a subtype of its promised type;
    /// - we can end a lifetime only if it has no borrows left (i.e. a borrow must have a live
    ///   lifetime);
    /// - we can end a lifetime only if there is no shorter live lifetime (i.e. a lifetime longer than
    ///   a live one is live too);
    /// - we can end a loan only if its lifetime is dead (i.e. a live lifetime keeps its loans alive);
    ///
    /// In practice, we do this on-demand: when we need to end a loan, we kill its lifetime, which
    /// requires first killing any borrows.
    #[derive(Default, Clone)]
    pub struct State {
        /// Whether this state is reachable from the start of the function.
        pub reachable: bool,
        /// The type of each local, potentially different from their real type because of borrows
        /// and stuff. A local has an entry iff it is allocated, or at least maybe-allocated
        /// depending on the path taken.
        ///
        /// Invariant: types are normalized. At each type node, we have at most one loan and one
        /// `MaybeMovedOut` (outside the loan), which bounds the size of types.
        pub place_tys: IndexMap<LocalId, Ty>,
        /// Locals initialized on at least one incoming path since their last `StorageLive`. Moving
        /// out does not clear this flag; used to detect bindings that require `mut`.
        pub initialized_locals: IndexVec<LocalId, bool>,
        /// Lifetimes live at this point.
        pub live_lifetimes: SeqHashSet<Region>,
        /// Outlives constraints at this point. An edge `a -> b` means `'a: 'b`.
        pub region_graph: TransitiveGraph<Region>,
    }

    /// A snapshot of the live state at a point, used to check for convergence.
    pub struct StateSnapshot {
        reachable: bool,
        /// Type of each place.
        place_tys: IndexMap<LocalId, Ty>,
        initialized_locals: IndexVec<LocalId, bool>,
        /// Subset of the graph on the live and fixed regions of the state.
        region_graph: TransitiveGraph<Region>,
    }

    impl State {
        pub fn is_default(&self) -> bool {
            self.place_tys.is_empty()
                && self
                    .initialized_locals
                    .iter()
                    .all(|initialized| !initialized)
                && self.live_lifetimes.is_empty()
                && self.region_graph.is_empty()
                && !self.reachable
        }

        /// Return the starting, return and panic states, and the outlives relations declared in
        /// the signature.
        pub fn new(
            generics: &GenericParams,
            signature: &FunSig,
            locals: &Locals,
        ) -> (Self, Self, Self, TransitiveGraph<Region>) {
            let mut outlives_graph = TransitiveGraph::new();
            outlives_graph.add_node(Region::Static);
            for region in generics.identity_args().regions {
                outlives_graph.add_node(region);
            }
            for OutlivesPred(longer, shorter) in generics
                .outlives
                .iter()
                .filter_map(|pred| pred.skip_binder.clone().move_from_under_binder())
            {
                outlives_graph.add_edge(longer, shorter);
            }

            let mut start_state = Self {
                reachable: true,
                place_tys: IndexMap::new(),
                initialized_locals: locals.locals.map_ref(|_| false),
                live_lifetimes: outlives_graph.nodes().collect(),
                region_graph: outlives_graph.clone(),
            };
            let mut return_state = start_state.clone();
            let panic_state = start_state.clone();

            return_state
                .place_tys
                .insert(LocalId::ZERO, signature.output.clone());

            start_state.prune();
            return_state.prune();
            (start_state, return_state, panic_state, outlives_graph)
        }

        pub fn deallocate(&mut self, local_id: LocalId) -> Option<Ty> {
            self.initialized_locals[local_id] = false;
            self.place_tys.remove(local_id)
        }

        pub fn type_of_local(&self, local_id: LocalId) -> Ty {
            self.place_tys
                .get(local_id)
                .cloned()
                .unwrap_or_else(Ty::moved_out)
        }

        pub fn prune(&mut self) {
            // Only lifetimes mentioned in a type are live (besides the signature lifetimes).
            let mut mentioned = SeqHashSet::new();
            for ty in &self.place_tys {
                ty.dyn_visit(|r: &Region| {
                    mentioned.insert(r.clone());
                });
            }
            self.live_lifetimes
                .retain(|lt| !lt.is_body() || mentioned.contains(lt));
        }

        /// Keep only regions used in the current state or in the body. Keeps any paths between
        /// these regions.
        pub fn prune_graph(&mut self, original_body_region_count: usize) {
            let regions = self
                .region_graph
                .nodes()
                .filter(|region| {
                    !region
                        .as_body()
                        .is_some_and(|id| id.index() >= original_body_region_count)
                        || self.live_lifetimes.contains(region)
                })
                .collect();
            self.region_graph = self.region_graph.restrict_to(&regions);
        }

        /// Snapshot the region graph, restricted to only live, frozen, or fixed regions.
        pub fn snapshot(&self, fixed_regions: &SeqHashSet<Region>) -> StateSnapshot {
            let mut state = self.clone();
            state.prune();
            let mut regions = state.live_lifetimes.clone();
            regions.extend(fixed_regions.iter().cloned());
            regions.extend(
                state
                    .region_graph
                    .nodes()
                    .filter(|region| !region.is_body()),
            );
            let region_graph = state.region_graph.restrict_to(&regions);

            StateSnapshot {
                reachable: state.reachable,
                place_tys: state.place_tys,
                initialized_locals: state.initialized_locals,
                region_graph,
            }
        }
    }

    impl StateSnapshot {
        /// Whether these states have the same types and outlives constraints. Region names must
        /// match.
        pub fn equivalent_to(&self, other: &Self) -> bool {
            if self.reachable != other.reachable
                || self.initialized_locals != other.initialized_locals
            {
                return false;
            }
            struct RelateRegions {
                relation: Relation<Region, Region>,
            }
            impl Visitor for RelateRegions {
                type Break = ();
            }

            // Check the two types for full equality, and record the regions they mention.
            impl ZipAst for RelateRegions {
                fn visit_region(
                    &mut self,
                    left: &Region,
                    right: &Region,
                ) -> ControlFlow<Self::Break> {
                    if left != right {
                        return Break(());
                    }
                    self.relation.insert(left.clone(), right.clone());
                    Continue(())
                }
            }

            let mut visitor = RelateRegions {
                relation: Relation::new(),
            };
            let local_ids: SeqHashSet<_> = self
                .place_tys
                .iter_indices()
                .chain(other.place_tys.iter_indices())
                .collect();
            let moved_out = Ty::moved_out();
            for local in local_ids {
                let left_ty = self.place_tys.get(local).unwrap_or(&moved_out);
                let right_ty = other.place_tys.get(local).unwrap_or(&moved_out);
                if visitor.visit(left_ty, right_ty).is_break() {
                    return false;
                }
            }
            for region in self.region_graph.nodes() {
                visitor.relation.insert(region.clone(), region);
            }

            // Check that the outlives graphs are equivalent modulo the region mapping.
            self.region_graph
                .equivalent_to(&other.region_graph, &visitor.relation)
        }
    }
}

impl Ty {
    /// Replace this type with another one. Returns the old value.
    fn replace_with(&mut self, ty: Ty) -> Ty {
        mem::replace(self, ty)
    }

    /// Take a loan of this type.
    fn take_loan(self, lt: Region, kind: BorrowKind) -> Ty {
        assert!(
            !matches!(
                self.kind(),
                TyKind::Loan(..) | TyKind::MovedOut | TyKind::MaybeMovedOut(_)
            ),
            "loans must not directly contain loans or moved-out values"
        );
        TyKind::Loan(lt, self, kind).into_ty()
    }

    /// Make a `MaybeMovedOut(Self)`.
    pub fn maybe_moved_out(self) -> Self {
        match self.kind() {
            TyKind::MovedOut | TyKind::MaybeMovedOut(_) => self,
            _ => TyKind::MaybeMovedOut(self).into_ty(),
        }
    }

    /// If the type is a loan, return its contents.
    fn skip_loans(&self) -> &Ty {
        let mut ty = self;
        while let TyKind::Loan(_, inner, _) | TyKind::TwoPhaseLoan { current: inner, .. } =
            ty.kind()
        {
            ty = inner;
        }
        ty
    }

    /// Remove loans in the value that aren't under an indirection and match the predicate.
    fn without_select_unindirected_loans(mut self, remove: impl Fn(BorrowKind) -> bool) -> Self {
        #[derive(Visitor)]
        struct SkipLoans<F> {
            remove: F,
        }

        impl<F: Fn(BorrowKind) -> bool> VisitAstMut for SkipLoans<F> {
            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Self::Break> {
                loop {
                    match ty.kind() {
                        TyKind::Loan(_, inner, kind) if (self.remove)(*kind) => {
                            *ty = inner.clone();
                        }
                        // Counts as a shared loan until activated.
                        TyKind::TwoPhaseLoan { current, .. }
                            if (self.remove)(BorrowKind::Shared) =>
                        {
                            *ty = current.clone();
                        }
                        _ => break,
                    }
                }
                match ty.kind() {
                    TyKind::Ref(..) | TyKind::RawPtr(..) | TyKind::Reserved(..) => {
                        ControlFlow::Continue(())
                    }
                    TyKind::Adt(tref, _) if tref.is_box() => ControlFlow::Continue(()),
                    _ => self.visit_inner(ty),
                }
            }
        }

        SkipLoans { remove }.visit(&mut self);
        self
    }

    fn without_unindirected_loans(self) -> Self {
        self.without_select_unindirected_loans(|_| true)
    }

    fn without_unindirected_unique_loans(self) -> Self {
        self.without_select_unindirected_loans(|kind| kind.is_mut())
    }

    /// The same type but with all loans and overrides removed. Only use if you're sure it's valid
    /// to ignore these.
    fn without_loans_and_overrides(mut self) -> Self {
        #[derive(Visitor)]
        struct SkipLoansAndOverrides;

        impl VisitAstMut for SkipLoansAndOverrides {
            fn enter_ty(&mut self, ty: &mut Ty) {
                while let TyKind::Loan(_, inner, _)
                | TyKind::Reserved(_, inner)
                | TyKind::TwoPhaseLoan { current: inner, .. } = ty.kind()
                {
                    *ty = inner.clone();
                }
            }
            fn enter_ty_kind(&mut self, kind: &mut TyKind) {
                match kind {
                    TyKind::Adt(_, override_) => *override_ = None,
                    TyKind::Array(_, _, _, override_) | TyKind::Slice(_, _, override_) => {
                        *override_ = None
                    }
                    _ => {}
                }
            }
        }

        SkipLoansAndOverrides.visit(&mut self);
        self
    }

    /// Return the type with the given lifetimes bottomed-out.
    fn without_lifetimes(mut self, lifetimes: &SeqHashSet<Region>) -> Ty {
        struct EndLifetimesVisitor<'a> {
            lifetimes: &'a SeqHashSet<Region>,
        }

        impl Visitor for EndLifetimesVisitor<'_> {
            type Break = std::convert::Infallible;
        }

        impl VisitAstMut for EndLifetimesVisitor<'_> {
            fn enter_ty(&mut self, ty: &mut Ty) {
                // Kill loans that use one of the lifetimes.
                loop {
                    match ty.kind() {
                        TyKind::Loan(region, inner, _) | TyKind::Reserved(region, inner)
                            if self.lifetimes.contains(region) =>
                        {
                            *ty = inner.clone();
                        }
                        TyKind::TwoPhaseLoan {
                            shared_for,
                            mut_region,
                            mut_loaned,
                            ..
                        } if self.lifetimes.contains(shared_for) => {
                            *ty = TyKind::Loan(
                                mut_region.clone(),
                                mut_loaned.clone(),
                                BorrowKind::Mut,
                            )
                            .into_ty();
                        }
                        _ => break,
                    }
                }
                // Can't partially invalidate a function pointer, therefore not an ADT either as
                // one of its params may be mentioned in a fn ptr.
                let may_contain_fn_ptr = match ty.kind() {
                    TyKind::FnPtr(_) => true,
                    TyKind::Adt(tref, None) => !tref.is_box() && !tref.is_tuple(),
                    _ => false,
                };
                if may_contain_fn_ptr
                    && ty
                        .collect_regions()
                        .iter()
                        .any(|r| self.lifetimes.contains(r))
                {
                    *ty = Ty::bottom();
                }
            }
            fn exit_ty(&mut self, ty: &mut Ty) {
                let turn_into_bottom = match ty.kind() {
                    // Kill any borrow that uses one of the lifetimes, and keep the others.
                    TyKind::Ref(_, region, ..) => self.lifetimes.contains(region),
                    // Also bottom-out `reserved bottom`, so that `reserved` always wraps a `&mut`.
                    TyKind::Reserved(_, inner) => inner.is_bottom(),
                    // Kill any other type that mentions the lifetime.
                    _ => ty
                        .collect_regions()
                        .iter()
                        .any(|region| self.lifetimes.contains(region)),
                };
                if turn_into_bottom {
                    *ty = Ty::bottom();
                }
            }
        }

        EndLifetimesVisitor { lifetimes }.visit_by_val_infallible(&mut self);
        self
    }
}

struct BodyCtxt<'a> {
    ctx: &'a TransformCtx,
    fmt_ctx: &'a FmtCtx<'a>,
    locals: &'a Locals,
    item_generics: &'a GenericParams,
    bound_body_regions: &'a Cell<usize>,
    /// Regions below this index occur in the original body.
    original_body_region_count: usize,
    /// State at this point. We update these during the inference phase, and check against them
    /// during the validation phase. An entry exists only if an incoming edge reached this point.
    join_states: RefCell<SeqHashMap<BlockId, State>>,
    /// Blocks that have several incoming edges and therefore participate in `join_states`.
    is_join_block: IndexVec<BlockId, bool>,
    block_kinds: IndexVec<BlockId, UnwindKind>,
    /// The lifetime relationships declared in the function signature. They must be upheld when
    /// exiting the function.
    signature_outlives: TransitiveGraph<Region>,
    /// The state expected when reaching a `return` statement.
    return_state: State,
    /// Locals in a global initializer are themselves globals and can live forever.
    is_global_initializer: bool,
    /// The state expected when reaching a panic.
    panic_state: State,
}

impl BodyCtxt<'_> {
    /// Execute the whole body several times, skipping blocks that don't need to be retried because
    /// they didn't change.
    fn infer_join_states(&self, blocks: &BodyContents, start_state: State) -> Result<(), Error> {
        let mut fixed_regions: SeqHashSet<Region> = self.signature_outlives.nodes().collect();
        // These are the regions mentioned in locals or the body itself. Keep these regions across
        // program points.
        fixed_regions
            .extend((0..self.original_body_region_count).map(|id| Region::Body(RegionId::new(id))));

        // For each single-predecessor block, record the incoming state.
        let mut incoming: IndexMap<BlockId, State> = IndexMap::new();
        incoming.insert(START_BLOCK_ID, start_state);
        // Record the last state at this join block.
        let mut last: IndexMap<BlockId, StateSnapshot> = IndexMap::new();

        // Bound inference to a quadratic number of block executions.
        for _ in 0..blocks.len() {
            let mut changed = false;
            for (block_id, block) in blocks.iter_enumerated() {
                let state = if self.is_join_block[block_id] {
                    self.join_states.borrow().get(&block_id).cloned()
                } else {
                    incoming.get(block_id).cloned()
                };
                let Some(state) = state else {
                    // `update_block_indices` sorts the blocks in reverse postorder, which guarantees
                    // we'll have reached the block with some state when we encounter it here.
                    panic!("reached a block with no inferred state");
                };
                let snapshot = state.snapshot(&fixed_regions);
                // Compare with the last run.
                if let Some(old) = last.get(block_id)
                    && old.equivalent_to(&snapshot)
                {
                    continue;
                }
                last.insert(block_id, snapshot);
                changed = true;

                let mut block = block.clone(); // Clone the block to discard any changes to it
                let span = block.terminator.span;
                let cursor = VecCursor::new(&mut block.statements);
                let mut runner = BorrowCheckCtxt::new(self, state, BorrowckPhase::Infer, cursor);
                let outgoing = runner.run_block(&mut block.terminator)?;
                for (target, mut edge) in outgoing {
                    if self.is_join_block[target] {
                        edge.goto_join(span, target)?
                    } else {
                        edge.state.prune_graph(self.original_body_region_count);
                        incoming.insert(target, edge.state);
                    }
                }
            }

            if !changed {
                break;
            }
        }
        Ok(())
    }

    /// Execute every block once, recording transitions to the inferred join states.
    fn validate(
        &self,
        blocks: &mut BodyContents,
        start_state: State,
        constrainable_lifetimes: Option<&SeqHashSet<Region>>,
    ) -> Result<Vec<OutlivesPred>, Error> {
        let mut new_outlives = SeqHashSet::new();
        // For each single-predecessor block, record the incoming state and statements needed to
        // reach that state.
        let mut incoming: IndexMap<BlockId, (State, Vec<Statement>)> = IndexMap::new();
        incoming.insert(START_BLOCK_ID, (start_state, Vec::new()));
        for (block_id, block) in blocks.iter_mut_enumerated() {
            let incoming_state = if self.is_join_block[block_id] {
                self.join_states
                    .borrow()
                    .get(&block_id)
                    .cloned()
                    .map(|state| (state, Vec::new()))
            } else {
                incoming.remove(block_id)
            };
            let Some((state, incoming_statements)) = incoming_state else {
                // `update_block_indices` sorts the blocks in reverse postorder, which guarantees
                // we'll have reached the block with some state when we encounter it here.
                return Err(Error::borrow_check(
                    "reached a block with no inferred state",
                ));
            };
            let span = block.terminator.span;
            let mut cursor = VecCursor::new(&mut block.statements);
            cursor.extend(incoming_statements);
            let mut block_runner =
                BorrowCheckCtxt::new(self, state, BorrowckPhase::Validate, cursor);
            block_runner
                .run_block(&mut block.terminator)
                .and_then(|outgoing| {
                    new_outlives.extend(self.check_signature_compatibility(
                        &block_runner.state.region_graph,
                        constrainable_lifetimes,
                    )?);
                    for (target, mut edge_runner) in outgoing {
                        let status = if self.is_join_block[target] {
                            // `split_merge_edges` ensures that the current block is a goto, which
                            // allows adding the transition statements to the current block.
                            assert!(block.terminator.kind.is_goto());
                            edge_runner.goto_join(span, target)
                        } else {
                            edge_runner
                                .state
                                .prune_graph(self.original_body_region_count);
                            Ok(())
                        };
                        let status = status.and_then(|()| {
                            self.check_signature_compatibility(
                                &edge_runner.state.region_graph,
                                constrainable_lifetimes,
                            )
                        });
                        if self.is_join_block[target] {
                            block_runner
                                .statements
                                .extend(edge_runner.statements.take());
                        } else {
                            // Record the target state and the statements needed to get there.
                            incoming
                                .insert(target, (edge_runner.state, edge_runner.statements.take()));
                        }
                        new_outlives.extend(status?);
                    }
                    Ok(())
                })
                .inspect_err(|err| block_runner.push_statement(err.to_statement(span)))?;
        }
        Ok(new_outlives.into_iter().collect())
    }

    /// Check that we don't require the lifetimes mentioned in the signature to be more constrained
    /// than they are in the signature.
    ///
    /// The exception is the `constrainable_lifetimes` set: these may be more constrained than
    /// declared, and we return these constraints as `OutlivesPred`. This is used for closure,
    /// for which rustc does not give us the full lifetime information.
    fn check_signature_compatibility(
        &self,
        graph: &TransitiveGraph<Region>,
        constrainable_lifetimes: Option<&SeqHashSet<Region>>,
    ) -> Result<Vec<OutlivesPred>, Error> {
        let regions = graph
            .nodes()
            .filter(|region| !region.is_body())
            .collect_vec();
        let mut new_constraints = Vec::new();
        for longer in &regions {
            // 'static, and any lifetime declared to outlive it, outlives every lifetime.
            if *longer == Region::Static
                || self
                    .signature_outlives
                    .has_edge_dont_observe_absent(longer, &Region::Static)
            {
                continue;
            }
            for shorter in &regions {
                if longer != shorter
                    && !self
                        .signature_outlives
                        .has_edge_dont_observe_absent(longer, shorter)
                    && graph.has_edge(longer, shorter)
                {
                    let pred = OutlivesPred(longer.clone(), shorter.clone());
                    if constrainable_lifetimes.is_some_and(|regions| {
                        regions.contains(longer) && regions.contains(shorter)
                    }) {
                        new_constraints.push(pred);
                    } else {
                        return Err(Error::borrow_check(format!(
                            "undeclared outlives relation {}",
                            pred.with_ctx(self.fmt_ctx),
                        )));
                    }
                }
            }
        }
        Ok(new_constraints)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BorrowckPhase {
    /// Compute join states without recording statements.
    Infer,
    /// Execute for real using the inferred join states, and record transitions as statements to
    /// form a trace.
    Validate,
}

/// Data to perform borrow-checking at a given program point.
struct BorrowCheckCtxt<'a, 'b, 'c> {
    body: &'b BodyCtxt<'a>,
    /// Current borrow-checking state.
    state: State,
    /// Lifetimes that must stay live for the duration of the current operation.
    frozen_lifetimes: SeqHashSet<Region>,
    /// Temporarily disable ending any lifetimes; used to try a fast path in joins.
    allow_lifetime_end: bool,
    /// Lifetimes currently being ended. They have already been removed from the live set, and
    /// must not be re-added while we're adjusting types.
    dying_lifetimes: HashSet<Region>,
    /// Locals whose new types must be recorded after the current statement has executed.
    updated_locals: SeqHashSet<LocalId>,
    /// This cursor keeps the yet-unprocessed statements of the current block (if any), and allows
    /// interspersing new statements during validation.
    statements: VecCursor<'c, Statement>,
    phase: BorrowckPhase,
}

impl<'krate> TypecheckCtx<'krate> for BorrowCheckCtxt<'krate, '_, '_> {
    fn krate(&self) -> &'krate TranslatedCrate {
        &self.body.ctx.translated
    }

    fn ambient_generics(&self) -> &GenericParams {
        self.body.item_generics
    }

    fn fresh_region(&mut self, span: Span) -> Region {
        let r = Region::Body(RegionId::from_usize(self.body.bound_body_regions.get()));
        self.body.bound_body_regions.update(|x| x + 1);
        self.state.region_graph.add_edge(Region::Static, r.clone());
        self.state.live_lifetimes.insert(r.clone());
        self.record(span, BorrowckStatement::LifetimeStart(r.clone()));
        r
    }

    fn start_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error> {
        if self.is_live(lifetime) {
            return Ok(());
        }
        self.state.region_graph.add_node(lifetime.clone());
        if self.state.live_lifetimes.insert(lifetime.clone()) {
            self.record(span, BorrowckStatement::LifetimeStart(lifetime.clone()));
        }
        Ok(())
    }

    fn end_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error> {
        if lifetime.is_lub() {
            return Err(Error::borrow_check(format!(
                "cannot end lifetime {}",
                lifetime.with_ctx(self.body.fmt_ctx)
            )));
        }
        if !self.is_live(lifetime) {
            return Ok(());
        }
        if !self.allow_lifetime_end {
            return Err(Error::borrow_check("lifetime ending is disabled"));
        }

        let lifetimes_to_end: SeqHashSet<Region> = self
            .state
            .region_graph
            .reachables(lifetime, self.state.live_lifetimes.iter().cloned())
            .into_iter()
            .sorted()
            .collect();
        self.state
            .live_lifetimes
            .retain(|lt| !lifetimes_to_end.contains(lt));
        self.dying_lifetimes
            .extend(lifetimes_to_end.iter().cloned());

        for lifetime in &lifetimes_to_end {
            match lifetime {
                Region::Var(_) => {
                    return Err(Error::borrow_check(format!(
                        "cannot end lifetime {} which comes from the function signature",
                        lifetime.with_ctx(self.body.fmt_ctx)
                    )));
                }
                Region::Static => return Err(Error::borrow_check("cannot end lifetime 'static")),
                _ if self.frozen_lifetimes.contains(lifetime) => {
                    return Err(Error::borrow_check(format!(
                        "cannot end lifetime {} required by the current operation",
                        lifetime.with_ctx(self.body.fmt_ctx)
                    )));
                }
                _ => {}
            }
        }
        for local in self.state.place_tys.iter_indices().collect_vec() {
            let place = self.body.locals.place_for_var(local);
            let ty = self.type_of_place(span, &place)?;
            let new_ty = ty.clone().without_lifetimes(&lifetimes_to_end);
            if new_ty != ty {
                self.set_place_subtype(span, &place, new_ty)?;
            }
        }
        for lifetime in &lifetimes_to_end {
            self.record(span, BorrowckStatement::LifetimeEnd(lifetime.clone()));
        }

        for lifetime in lifetimes_to_end {
            self.dying_lifetimes.remove(&lifetime);
        }
        Ok(())
    }

    fn with_live_lifetimes<R>(
        &mut self,
        span: Span,
        regions: &SeqHashSet<Region>,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        for region in regions {
            self.start_lifetime(span, region)?;
        }
        let old_len = self.frozen_lifetimes.len();
        self.frozen_lifetimes.extend(regions.iter().cloned());
        let result = f(self);
        self.frozen_lifetimes.truncate(old_len);
        result
    }

    fn require_outlives(
        &mut self,
        span: Span,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error> {
        if longer.is_erased() || shorter.is_erased() {
            return Err(Error::borrow_check(
                "can't relate erased lifetimes to other lifetimes",
            ));
        }
        if shorter.is_lub() {
            return Err(Error::malformed(
                "a LUB lifetime cannot appear on the right-hand side of an outlives predicate",
            ));
        }
        if self.dying_lifetimes.contains(shorter) {
            // Everything is longer than a dead region.
        } else if self.dying_lifetimes.contains(longer) {
            // Only dead regions are shorter than a dead region.
            self.end_lifetime(span, shorter)?;
        } else {
            self.start_lifetime(span, shorter)?;
            self.start_lifetime(span, longer)?;
            let added = self
                .state
                .region_graph
                .add_edge(longer.clone(), shorter.clone());
            if added {
                self.record(
                    span,
                    BorrowckStatement::NowOutlives(longer.clone(), shorter.clone()),
                );
            }
        }
        Ok(())
    }

    fn type_of_local(&self, local_id: LocalId) -> Ty {
        self.state.type_of_local(local_id)
    }

    fn take_borrow(
        &mut self,
        span: Span,
        place: &Place,
        lifetime: Region,
        borrow_kind: BorrowKind,
    ) -> Result<Ty, Error> {
        let borrow_kind = match borrow_kind {
            // `uniq` permits an immutable binding, checked in `prepare_place_for_access`, but
            // otherwise behaves like `mut` here.
            BorrowKind::UniqueImmutable => BorrowKind::Mut,
            // Model shallow shared borrows as deep shared ones, which disallows mutating the inner
            // places.
            BorrowKind::Shallow => BorrowKind::Shared,
            borrow_kind => borrow_kind,
        };
        self.start_lifetime(span, &lifetime)?;
        let ref_kind = RefKind::from(borrow_kind);
        if let Some(global) = place.global_base() {
            // Thread-local statics can't be borrowed for `'static` so we'd have to track a loan
            // for them.
            if let Ok(decl) = self.get_item(global.id)
                && matches!(
                    decl.global_kind,
                    GlobalKind::Static {
                        is_thread_local: true,
                        ..
                    }
                )
            {
                return Err(Error::unsupported("borrow of a thread-local static"));
            }
            if ref_kind.is_mut() {
                return Err(Error::unsupported("mutable borrow of a global"));
            }
            return Ok(TyKind::Ref(ref_kind, lifetime, place.ty().clone(), None).into_ty());
        }
        if ref_kind.is_shared()
            && let Some(bounds) = self.derefs_inside_shared_borrow(span, place)?
        {
            // Rv-SharedBorrow-Borrow / Rv-SharedBorrow-Loan.
            for source in &bounds {
                self.require_outlives(span, source, &lifetime)?;
            }
            let borrowed_ty = place.ty().clone();
            Ok(TyKind::Ref(ref_kind, lifetime, borrowed_ty, None).into_ty())
        } else {
            // Rv-MutableBorrow / Rv-SharedBorrow-Fresh.
            let borrowed_ty = self.type_of_place(span, place)?;
            let promised_ty = if ref_kind.is_mut() {
                // We cannot promise that we'll give back some loans or specific variants.
                borrowed_ty
                    .clone()
                    .without_loans_and_overrides()
                    .replace_regions(|| self.fresh_region(span))
            } else {
                borrowed_ty.clone()
            };
            if matches!(borrow_kind, BorrowKind::TwoPhaseMut) {
                let shared_for = self.fresh_region(span);
                self.require_outlives(span, &lifetime, &shared_for)?;
                let loan = TyKind::TwoPhaseLoan {
                    shared_for: shared_for.clone(),
                    current: borrowed_ty,
                    promised: promised_ty.clone(),
                    mut_region: lifetime.clone(),
                    mut_loaned: promised_ty.clone(),
                }
                .into_ty();
                self.set_place_type(span, place, loan)?;
                let borrow = TyKind::Ref(ref_kind, lifetime, promised_ty, None).into_ty();
                return Ok(TyKind::Reserved(shared_for, borrow).into_ty());
            }
            let loan = promised_ty.clone().take_loan(lifetime.clone(), borrow_kind);
            self.set_place_type(span, place, loan)?;

            // Shared references can ignore shared loans inside them.
            let borrowed_ty = if ref_kind.is_shared() {
                borrowed_ty.without_unindirected_loans()
            } else {
                borrowed_ty
            };
            let promised_ty =
                (ref_kind.is_mut() && promised_ty != borrowed_ty).then_some(promised_ty);
            Ok(TyKind::Ref(ref_kind, lifetime, borrowed_ty, promised_ty).into_ty())
        }
    }

    fn lifetime_outlives_dont_observe_absent(&self, longer: &Region, shorter: &Region) -> bool {
        longer == shorter
            || matches!(longer, Region::Static)
            || (self.is_live(longer)
                && self.is_live(shorter)
                && self
                    .state
                    .region_graph
                    .has_edge_dont_observe_absent(longer, shorter))
    }

    fn raise_incompatible_types(&mut self, subtype: &Ty, supertype: &Ty) -> Result<!, Error> {
        Err(Error::borrow_check(format!(
            "{} is not a subtype of {}",
            subtype.with_ctx(self.body.fmt_ctx),
            supertype.with_ctx(self.body.fmt_ctx),
        )))
    }
}

impl<'a, 'b, 'c> BorrowCheckCtxt<'a, 'b, 'c> {
    fn new(
        body: &'b BodyCtxt<'a>,
        state: State,
        phase: BorrowckPhase,
        statements: VecCursor<'c, Statement>,
    ) -> Self {
        Self {
            body,
            state,
            frozen_lifetimes: SeqHashSet::new(),
            allow_lifetime_end: true,
            dying_lifetimes: HashSet::new(),
            updated_locals: SeqHashSet::new(),
            statements,
            phase,
        }
    }

    fn is_live(&self, region: &Region) -> bool {
        matches!(region, Region::Lub(_) | Region::Var(_) | Region::Static)
            || self.state.live_lifetimes.contains(region)
    }

    fn record(&mut self, span: Span, kind: BorrowckStatement) {
        self.push_statement(Statement::new(span, StatementKind::Borrowck(kind)));
    }

    fn push_statement(&mut self, statement: Statement) {
        if self.phase == BorrowckPhase::Validate {
            self.statements.push(statement);
        }
    }

    /// Iterate over the subplaces inside-out, along with their current type.
    fn type_of_subplaces<'p>(
        &'p mut self,
        span: Span,
        place: &'p Place,
    ) -> impl Iterator<Item = Result<(&'p Place, Ty), Error>> + 'p {
        let mut inner_ty: Option<Ty> = None;
        place
            .subplaces()
            .collect_vec()
            .into_iter()
            .rev()
            .map(move |place| {
                let ty = match &place.kind {
                    PlaceKind::Local(local_id) => self.type_of_local(*local_id),
                    PlaceKind::Projection(_, projection) => {
                        self.project_type(span, inner_ty.as_ref().unwrap(), projection)?
                    }
                    PlaceKind::Global(_) => place.ty().clone(),
                };
                inner_ty = Some(ty.clone());
                Ok((place, ty))
            })
    }

    /// Find the innermost enclosing shared loan or borrow to reborrow from (if any), and also list
    /// the lifetimes of all the derefs (shared or mutable) leading up to it. All of these must
    /// outlive the new borrow.
    fn derefs_inside_shared_borrow(
        &mut self,
        span: Span,
        place: &Place,
    ) -> Result<Option<Vec<Region>>, Error> {
        let mut inner_ty: Option<Ty> = None;
        let mut bounds: Option<Vec<Region>> = None;
        let mut inside_shared_deref = false;
        // Pick the last deref/loan, which corresponds to the innermost type.
        for place_and_ty in self.type_of_subplaces(span, place) {
            let (place, ty) = place_and_ty?;
            if matches!(place.as_projection(), Some((_, ProjectionElem::Deref)))
                && let Some(inner_ty) = &inner_ty
                && let TyKind::Ref(kind, region, ..) = inner_ty.skip_loans().kind()
            {
                if kind.is_shared() {
                    // Rv-SharedBorrow-Borrow can start at the innermost shared reference.
                    bounds = Some(vec![region.clone()]);
                    inside_shared_deref = true;
                } else if let Some(bounds) = &mut bounds {
                    // PlaceProj-Deref-MutableBorrow under capability `deref β`.
                    bounds.push(region.clone());
                }
            }
            match ty.kind() {
                // Rv-SharedBorrow-Loan; moreover a loan behind a shared reference cannot restart
                // the bounds.
                TyKind::Loan(region, _, BorrowKind::Shared) if !inside_shared_deref => {
                    bounds = Some(vec![region.clone()]);
                }
                // Rv-SharedBorrow-Loan, treating the reservation as a shared loan, or
                // PlaceProj-Enter-ReservedLoan when already reborrowing with capability `deref β`.
                TyKind::TwoPhaseLoan { shared_for, .. } => {
                    bounds.get_or_insert_default().push(shared_for.clone());
                }
                _ => {}
            }
            inner_ty = Some(ty);
        }
        Ok(bounds)
    }

    /// Check the local's annotations against its current type, modulo loans and bottoms.
    fn check_local_type(&mut self, span: Span, local: LocalId, ty: &Ty) -> Result<(), Error> {
        let decl = &self.body.locals[local];
        if decl.borrowck_constraints.is_empty()
            || matches!(ty.kind(), TyKind::Bottom | TyKind::MovedOut)
        {
            return Ok(());
        }
        // Infer a type for the local that matches the annotations, then check if we can assign our
        // new type into it.
        let mut local_ty = decl.ty.clone();
        let mut regions = SeqHashMap::new();
        local_ty.dyn_visit_mut(|region: &mut Region| {
            if region.is_body() {
                *region = regions
                    .entry(region.clone())
                    .or_insert_with(|| self.fresh_region(span))
                    .clone();
            }
        });
        for constraint in &decl.borrowck_constraints {
            if constraint.place.local_id() != Some(local) {
                return Err(Error::malformed("annotation on a different local"));
            }
            let mut place_ty = local_ty.clone();
            for projection in constraint
                .place
                .projections()
                .collect_vec()
                .into_iter()
                .rev()
            {
                self.check_wf(span, projection)?;
                place_ty = self.project_type(span, &place_ty, projection)?;
            }
            self.check_wf(span, &constraint.ty)?;
            self.subtypecheck(span).relate_modulo_loans_and_bottoms(
                constraint.variance,
                &place_ty,
                &constraint.ty,
            )?;
        }
        self.subtypecheck(span)
            .relate_modulo_loans_and_bottoms(Variance::Covariant, ty, &local_ty)
    }

    fn check_type_constraint(
        &mut self,
        span: Span,
        place_ty: &Ty,
        constraint: &PlaceTypeConstraint,
    ) -> Result<(), Error> {
        let PlaceTypeConstraint { ty, variance, .. } = constraint;
        self.check_wf(span, ty)?;
        match variance {
            Variance::Covariant => self.ensure_subtype(span, place_ty, ty),
            Variance::Contravariant => self.ensure_subtype(span, ty, place_ty),
            Variance::Invariant => {
                self.ensure_subtype(span, place_ty, ty)?;
                self.ensure_subtype(span, ty, place_ty)
            }
            Variance::Bivariant => Ok(()),
            Variance::Unknown => Err(Error::malformed("type constraint with unknown variance")),
        }
    }

    /// Overrides the type of this place. Also returns the `SetType` statement this creates.
    fn update_place_type(
        &mut self,
        span: Span,
        place: &Place,
        new_ty: Ty,
    ) -> Result<(Ty, BorrowckStatement), Error> {
        fn set_projected_ty<'k>(
            ctx: &mut impl TypecheckCtx<'k>,
            span: Span,
            ty: &mut Ty,
            projs: &[&ProjectionElem],
            new_ty: Ty,
        ) -> Result<Ty, Error> {
            use ProjectionElem::*;
            match projs {
                [] => Ok(ty.replace_with(new_ty)),
                _ if let TyKind::Loan(_, inner, kind) = &mut *ty.as_mut() => {
                    if kind.is_unique() {
                        Err(ProjectError::ProjectMutLoan.into())
                    } else {
                        set_projected_ty(ctx, span, inner, projs, new_ty)
                    }
                }
                _ if let TyKind::TwoPhaseLoan { current, .. } = &mut *ty.as_mut() => {
                    set_projected_ty(ctx, span, current, projs, new_ty)
                }
                [projs @ .., proj] => {
                    let projected_ty = ctx.project_type(span, ty, proj)?;
                    let kind: &mut TyKind = &mut ty.as_mut();
                    let sub_ty = match proj {
                        Deref => {
                            if let TyKind::Adt(tref, adt_override) = kind
                                && tref.is_box()
                            {
                                let adt_override =
                                    adt_override.get_or_insert_with(|| AdtOverride {
                                        variant: None,
                                        field_types: IndexMap::new(),
                                    });
                                adt_override
                                    .field_types
                                    .get_or_insert_with(FieldId::ZERO, || projected_ty)
                            } else {
                                if let TyKind::Ref(RefKind::Mut, _, current, promised @ None) = kind
                                {
                                    *promised = Some(current.clone());
                                }
                                kind.builtin_deref_mut()
                                    .ok_or(ProjectError::InvalidProjection)?
                            }
                        }
                        Field(variant_id, field_id) => {
                            let TyKind::Adt(_, adt_override) = kind else {
                                return Err(ProjectError::InvalidProjection.into());
                            };
                            let adt_override = adt_override.get_or_insert_with(|| AdtOverride {
                                variant: *variant_id,
                                field_types: IndexMap::new(),
                            });
                            adt_override
                                .field_types
                                .get_or_insert_with(*field_id, || projected_ty)
                        }
                        PtrMetadata | Offset { .. } => {
                            return Err(ProjectError::CannotMutate.into());
                        }
                        Index { .. } => match kind {
                            TyKind::Array(inner, _, _, slice_override @ None)
                            | TyKind::Slice(inner, _, slice_override @ None) => {
                                &mut slice_override
                                    .insert(SliceOverride {
                                        index: SymbolicVal::fresh(),
                                        value: inner.clone(),
                                    })
                                    .value
                            }
                            TyKind::Array(_, _, _, Some(_)) | TyKind::Slice(_, _, Some(_)) => {
                                return Err(ProjectError::UnknownIndexOverride.into());
                            }
                            _ => return Err(ProjectError::InvalidProjection.into()),
                        },
                        Subslice { .. } => match kind {
                            TyKind::Slice(_, _, None) => {
                                let mut slice_ty = kind.clone().into_ty();
                                let result =
                                    set_projected_ty(ctx, span, &mut slice_ty, projs, new_ty)?;
                                *kind = slice_ty.kind().clone();
                                return Ok(result);
                            }
                            TyKind::Array(inner, _, sized, slice_override @ None) => {
                                let mut slice_ty =
                                    TyKind::Slice(inner.clone(), sized.clone(), None).into_ty();
                                let result =
                                    set_projected_ty(ctx, span, &mut slice_ty, projs, new_ty)?;

                                let mut loans = Vec::new();
                                while let TyKind::Loan(region, inner, kind) = slice_ty.kind() {
                                    loans.push((region.clone(), *kind));
                                    slice_ty = inner.clone();
                                }
                                let mut override_ = match slice_ty.kind() {
                                    TyKind::Slice(inner, _, None) => inner.clone(),
                                    TyKind::Slice(_, _, Some(override_)) => override_.value.clone(),
                                    TyKind::Bottom => Ty::bottom(),
                                    _ => return Err(ProjectError::InvalidProjection.into()),
                                };
                                for (region, kind) in loans.into_iter().rev() {
                                    override_ = override_.take_loan(region, kind);
                                }
                                *slice_override = Some(SliceOverride {
                                    index: SymbolicVal::fresh(),
                                    value: override_,
                                });
                                return Ok(result);
                            }
                            TyKind::Array(_, _, _, Some(_)) | TyKind::Slice(_, _, Some(_)) => {
                                return Err(ProjectError::UnknownIndexOverride.into());
                            }
                            _ => return Err(ProjectError::InvalidProjection.into()),
                        },
                    };
                    set_projected_ty(ctx, span, sub_ty, projs, new_ty)
                }
            }
        }
        let mut place = place;
        let mut projs = Vec::new();
        let local_id = loop {
            match &place.kind {
                PlaceKind::Local(local_id) => break *local_id,
                PlaceKind::Projection(subplace, pj) => {
                    projs.push(pj);
                    place = subplace;
                }
                PlaceKind::Global(_) => {
                    return Err(Error::unsupported("global place override"));
                }
            }
        };
        let local_place = place.clone();
        let mut local_ty = self.type_of_local(local_id);
        let old_ty = set_projected_ty(self, span, &mut local_ty, &projs, new_ty)?;
        self.check_local_type(span, local_id, &local_ty)?;
        self.state.place_tys.insert(local_id, local_ty.clone());
        Ok((
            old_ty,
            BorrowckStatement::SetType(PlaceTypeConstraint {
                place: local_place,
                ty: local_ty.clone(),
                variance: Variance::Covariant,
            }),
        ))
    }

    /// Sets the type of this place.
    fn set_place_type(&mut self, span: Span, place: &Place, new_ty: Ty) -> Result<Ty, Error> {
        let (old_ty, _) = self.update_place_type(span, place, new_ty.clone())?;
        if old_ty != new_ty {
            self.updated_locals.insert(place.local_id().unwrap());
        }
        Ok(old_ty)
    }
    /// Change the type of the place via subtyping.
    fn set_place_subtype(&mut self, span: Span, place: &Place, new_ty: Ty) -> Result<(), Error> {
        let current_ty = self.type_of_place(span, place)?;
        self.ensure_subtype(span, &current_ty, &new_ty)?;
        let (old_ty, st) = self.update_place_type(span, place, new_ty.clone())?;
        if old_ty != new_ty {
            self.record(span, st);
        }
        Ok(())
    }

    /// Transform this state into the target state, recording the changes needed as statements.
    fn transition_to(&mut self, span: Span, target: &State) -> Result<(), Error> {
        if self.state.reachable && !target.reachable {
            return Err(Error::borrow_check(
                "reachable code transitions to an unreachable state",
            ));
        }
        // Start lifetimes.
        for region in target
            .live_lifetimes
            .iter()
            .filter(|&region| region.is_body())
        {
            self.start_lifetime(span, region)?;
        }

        // Change the type of locals.
        let local_ids: SeqHashSet<LocalId> = self
            .state
            .place_tys
            .iter_indices()
            .chain(target.place_tys.iter_indices())
            .collect();
        for local in local_ids {
            let place = self.body.locals.place_for_var(local);
            let target_ty = target.type_of_local(local);
            self.set_place_subtype(span, &place, target_ty)?;
        }

        self.state.prune();
        Ok(())
    }

    /// Make the projection legal by ending any mutable loans and incompatible overrides along it.
    fn ensure_can_project(&mut self, span: Span, place: &Place) -> Result<(), Error> {
        if let Some((subplace, projection)) = place.as_projection() {
            self.ensure_can_project(span, subplace)?;

            let mut ty = self.type_of_place(span, subplace)?;
            loop {
                match ty.kind() {
                    TyKind::Loan(region, inner, kind) => {
                        if kind.is_unique() {
                            self.end_lifetime(span, region)?;
                        }
                        ty = inner.clone();
                    }
                    TyKind::Reserved(region, inner) => {
                        self.end_lifetime(span, region)?;
                        ty = inner.clone();
                    }
                    TyKind::TwoPhaseLoan { current, .. } => ty = current.clone(),
                    _ => break,
                }
            }

            match projection {
                ProjectionElem::Field(..)
                    if let Some(type_ref) = ty.as_adt()
                        && let Some(type_decl) = self.krate().type_decls.get(type_ref.id)
                        && type_decl.kind.is_union() =>
                {
                    return Err(Error::unsupported("union field access"));
                }
                ProjectionElem::Field(Some(variant), _) => {
                    let TyKind::Adt(tref, adt_override) = ty.kind() else {
                        return Err(Error::malformed(
                            "enum field access but the type is not an ADT",
                        ));
                    };
                    // Check that the right variant is active.
                    if let Some(active) = adt_override.as_ref().and_then(|o| o.variant) {
                        if active != *variant {
                            return Err(Error::borrow_check(
                                "to access an enum field, the right variant must be active",
                            ));
                        }
                    } else {
                        // A single-variant enum needs no discriminant test.
                        let single_variant = self.krate().type_decls.get(tref.id).is_some_and(|decl| {
                                matches!(&decl.kind, TypeDeclKind::Enum(variants) if variants.len() == 1)
                            });
                        if !single_variant {
                            return Err(Error::borrow_check(
                                "to access an enum field, the right variant must be active",
                            ));
                        }
                    }
                }
                ProjectionElem::Index { .. } | ProjectionElem::Subslice { .. } => {
                    if matches!(
                        projection,
                        ProjectionElem::Index { offset, .. }
                            if matches!(offset.as_ref(), Operand::Const(_))
                    ) || matches!(projection, ProjectionElem::Subslice { .. })
                    {
                        return Err(Error::unsupported("slice patterns"));
                    }
                    // Remove the index override if any, as that prevents projection.
                    let folded = self
                        .fold_slice_override(span, &ty)
                        .map_err(|(left, right)| {
                            Error::unsupported(format!(
                                "unsupported element type join while folding {}: {} ^ {}",
                                subplace.with_ctx(self.body.fmt_ctx),
                                left.with_ctx(self.body.fmt_ctx),
                                right.with_ctx(self.body.fmt_ctx),
                            ))
                        })?;
                    if ty != folded {
                        self.set_place_subtype(span, subplace, folded)?;
                    }
                }
                _ => {}
            }
        }

        Ok(())
    }

    fn prepare_place_for_access(
        &mut self,
        span: Span,
        place: &mut Place,
        access: PlaceAccess,
    ) -> Result<(), Error> {
        self.ensure_can_project(span, place)?;
        let place_ty = self.type_of_place(span, place)?;

        // Disallow mutable accesses to immutable bindings.
        if matches!(
            access,
            PlaceAccess::Write
                | PlaceAccess::WriteDiscriminant
                | PlaceAccess::Borrow(_, BorrowKind::Mut | BorrowKind::TwoPhaseMut)
                | PlaceAccess::RawBorrow(RefKind::Mut)
        ) {
            // The first write to an immutable local is allowed; others aren't.
            let first_write_to_immutable = matches!(access, PlaceAccess::Write)
                && place
                    .as_local()
                    .is_some_and(|local| !self.state.initialized_locals[local]);
            if !first_write_to_immutable {
                for subplace in place.subplaces() {
                    match &subplace.kind {
                        PlaceKind::Projection(base, ProjectionElem::Deref) => {
                            // Access through references/pointers doesn't need the binding to be
                            // mutable. Access through boxes does however.
                            if matches!(
                                base.ty().skip_loans().kind(),
                                TyKind::Ref(..) | TyKind::RawPtr(..)
                            ) {
                                break;
                            }
                        }
                        // If we reach here, the local is being directly written to, and not for the first time.
                        PlaceKind::Local(local) if !self.body.locals[*local].mutable => {
                            return Err(Error::borrow_check(
                                "mutable access to an immutable local",
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }

        match access {
            PlaceAccess::Copy
            | PlaceAccess::Move
            | PlaceAccess::Borrow(..)
            | PlaceAccess::RawBorrow(..) => {
                struct CheckInitialized;
                impl Visitor for CheckInitialized {
                    type Break = ();
                }
                impl VisitAst for CheckInitialized {
                    fn visit_ty(&mut self, ty: &Ty) -> ControlFlow<Self::Break> {
                        match ty.kind() {
                            TyKind::MovedOut | TyKind::MaybeMovedOut(_) | TyKind::Bottom => {
                                ControlFlow::Break(())
                            }
                            // Skip promised types.
                            TyKind::Ref(_, _, current, _)
                            | TyKind::TwoPhaseLoan { current, .. } => self.visit(current),
                            _ => self.visit_inner(ty),
                        }
                    }
                }
                if CheckInitialized.visit(&place_ty).is_break() {
                    return Err(Error::borrow_check("cannot use an uninitialized value"));
                }
            }
            PlaceAccess::Match | PlaceAccess::ReadDiscriminant => {
                // Reading a discriminant does not need the rest of the value to be initialized
                // (well, maybe it should, because niches, but that's another topic).
                if matches!(
                    place_ty.skip_loans().kind(),
                    TyKind::Bottom | TyKind::MovedOut | TyKind::MaybeMovedOut(_)
                ) {
                    return Err(Error::borrow_check(
                        "cannot read an uninitialized discriminant",
                    ));
                }
            }
            PlaceAccess::Mention
            | PlaceAccess::Write
            | PlaceAccess::WriteDiscriminant
            | PlaceAccess::Drop
            | PlaceAccess::StorageDead => {}
        }
        let supertype = match access {
            PlaceAccess::Borrow(_, BorrowKind::Shared | BorrowKind::Shallow)
            | PlaceAccess::RawBorrow(RefKind::Shared)
            | PlaceAccess::Copy => place_ty.clone().without_unindirected_unique_loans(),
            // Because of niches we need to be able to read the whole place.
            PlaceAccess::ReadDiscriminant | PlaceAccess::Match => {
                place_ty.clone().without_unindirected_unique_loans()
            }

            PlaceAccess::Write
            | PlaceAccess::WriteDiscriminant
            | PlaceAccess::Move
            | PlaceAccess::Drop
            | PlaceAccess::Borrow(
                _,
                BorrowKind::Mut | BorrowKind::TwoPhaseMut | BorrowKind::UniqueImmutable,
            )
            | PlaceAccess::RawBorrow(RefKind::Mut) => {
                // Forbid mutable access inside a shared borrow or a loan.
                for place in place.subplaces() {
                    let Some((base, projection)) = place.as_projection() else {
                        continue;
                    };
                    if matches!(access, PlaceAccess::Move)
                        && matches!(projection, ProjectionElem::Index { .. })
                    {
                        return Err(Error::borrow_check("cannot move out of an array or slice"));
                    }
                    let mut ty = &self.type_of_place(span, base)?;
                    loop {
                        match ty.kind() {
                            TyKind::Loan(region, inner, _) => {
                                self.end_lifetime(span, region)?;
                                ty = inner;
                            }
                            TyKind::TwoPhaseLoan {
                                shared_for,
                                mut_region,
                                mut_loaned,
                                ..
                            } => {
                                self.end_lifetime(span, shared_for)?;
                                self.end_lifetime(span, mut_region)?;
                                ty = mut_loaned;
                            }
                            _ => break,
                        }
                    }
                    if matches!(projection, ProjectionElem::Deref) {
                        match ty.kind() {
                            TyKind::Ref(RefKind::Mut, ..) | TyKind::RawPtr(.., RefKind::Mut)
                                if matches!(access, PlaceAccess::Move) =>
                            {
                                return Err(Error::borrow_check(
                                    "cannot move out of a mutable reference or pointer",
                                ));
                            }
                            TyKind::Ref(RefKind::Shared, ..) => {
                                return Err(Error::borrow_check(
                                    "mutable access through a shared reference",
                                ));
                            }
                            TyKind::RawPtr(.., RefKind::Shared) => {
                                return Err(Error::borrow_check(
                                    "mutable access through a `const` pointer",
                                ));
                            }
                            // Mutable access through a raw pointer is fine even if the pointer is
                            // inside a shared ref.
                            TyKind::RawPtr(.., RefKind::Mut) => break,
                            _ => {}
                        }
                    }
                }

                Ty::bottom()
            }

            PlaceAccess::StorageDead => Ty::bottom(),
            PlaceAccess::Mention => place_ty.clone(),
        };
        let place_ty = self.type_of_place(span, place)?;
        self.ensure_subtype(span, &place_ty, &supertype)?;
        Ok(())
    }

    fn join(&mut self, span: Span, other: &State) -> Result<(), Error> {
        if other.is_default() {
            return Ok(());
        }
        if self.state.is_default() {
            self.state = other.clone();
            return Ok(());
        }

        let State {
            reachable: other_reachable,
            place_tys: other_place_tys,
            initialized_locals: other_initialized_locals,
            live_lifetimes: other_live_lifetimes,
            ..
        } = other;

        // Try to transition directly first. This avoids changing lifetime names each time around a
        // loop.
        let mut incoming = self.fork();
        incoming.allow_lifetime_end = false;
        if incoming.transition_to(span, other).is_ok()
            && let _ = incoming
                .state
                .prune_graph(self.body.original_body_region_count)
            && let _ = incoming.state.region_graph.merge(&other.region_graph)
            && self
                .body
                .check_signature_compatibility(&incoming.state.region_graph, None)
                .is_ok()
        {
            self.state = incoming.state;
            self.state.reachable |= other_reachable;
            for (local, initialized) in other_initialized_locals.iter_enumerated() {
                self.state.initialized_locals[local] |= initialized;
            }
            return Ok(());
        }

        // Compute the candidate joined state.
        let target_state = {
            let old_self_state = self.state.clone();
            self.state.reachable |= other_reachable;
            for (local, initialized) in other_initialized_locals.iter_enumerated() {
                self.state.initialized_locals[local] |= initialized;
            }
            self.state
                .live_lifetimes
                .extend(other_live_lifetimes.iter().cloned());

            let local_ids: SeqHashSet<_> = self
                .state
                .place_tys
                .iter_indices()
                .chain(other_place_tys.iter_indices())
                .collect();
            let local_tys: Vec<_> = local_ids
                .into_iter()
                .map(|local_id| {
                    let left = self.state.type_of_local(local_id);
                    let right = other.type_of_local(local_id);
                    (local_id, left, right)
                })
                .collect();

            let mut place_tys = IndexMap::new();
            for (local_id, left, right) in local_tys {
                match self.join_tys(span, &left, &right) {
                    Ok(joined) => {
                        place_tys.insert(local_id, joined);
                    }
                    Err((l, r)) => {
                        return Err(self::Error::unsupported(format!(
                            "unsupported type join for local {}: {} ^ {}",
                            local_id.with_ctx(self.body.fmt_ctx),
                            l.with_ctx(self.body.fmt_ctx),
                            r.with_ctx(self.body.fmt_ctx),
                        )));
                    }
                }
            }
            self.state.place_tys = place_tys;
            self.state.prune();
            mem::replace(&mut self.state, old_self_state)
        };

        // Check that each source state can transition using its own state before merging.
        self.transition_to(span, &target_state)?;
        let mut right =
            BorrowCheckCtxt::new(self.body, other.clone(), self.phase, VecCursor::owned());
        right.transition_to(span, &target_state)?;

        // Prune each graph before merging, so discarded regions don't connect the two branches.
        self.state.prune_graph(self.body.original_body_region_count);
        right
            .state
            .prune_graph(self.body.original_body_region_count);
        self.state.region_graph.merge(&right.state.region_graph);
        self.state.reachable = target_state.reachable;
        self.state.initialized_locals = target_state.initialized_locals;
        Ok(())
    }

    fn record_updated_types(&mut self, span: Span) -> Result<(), Error> {
        for local in std::mem::take(&mut self.updated_locals) {
            let place = self.body.locals.place_for_var(local);
            let ty = self.type_of_place(span, &place)?;
            self.record(
                span,
                BorrowckStatement::SetType(PlaceTypeConstraint {
                    place,
                    ty,
                    variance: Variance::Invariant,
                }),
            );
        }
        Ok(())
    }

    /// Fork the current state, starting a separate trace for an outgoing edge.
    fn fork(&self) -> BorrowCheckCtxt<'a, 'b, 'static> {
        BorrowCheckCtxt::new(
            self.body,
            self.state.clone(),
            self.phase,
            VecCursor::owned(),
        )
    }

    /// Record that we reached a join point: in infer mode, this joins the current state with the
    /// recorded join state; in validation mode, this transitions to the recorded join state.
    fn goto_join(&mut self, span: Span, point: BlockId) -> Result<(), Error> {
        if !self.body.is_join_block[point] {
            return Ok(());
        }
        let target = self.body.join_states.borrow().get(&point).cloned();
        match self.phase {
            BorrowckPhase::Infer => {
                if let Some(target) = target {
                    self.join(span, &target)?;
                }
                self.state.prune();
                self.state.prune_graph(self.body.original_body_region_count);
                self.body
                    .join_states
                    .borrow_mut()
                    .insert(point, self.state.clone());
            }
            BorrowckPhase::Validate => {
                let target = target
                    .ok_or_else(|| Error::borrow_check("reached a join with no inferred state"))?;
                self.transition_to(span, &target)?;
                self.state.prune_graph(self.body.original_body_region_count);
                for (longer, shorter) in self.state.region_graph.edges_skeleton() {
                    if longer != Region::Static && !target.region_graph.has_edge(&longer, &shorter)
                    {
                        return Err(Error::borrow_check(format!(
                            "join state is missing outlives relation {}",
                            OutlivesPred(longer, shorter).with_ctx(self.body.fmt_ctx),
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Execute this block. Returns a context for every successor.
    fn run_block(
        &mut self,
        terminator: &mut Terminator,
    ) -> Result<Vec<(BlockId, BorrowCheckCtxt<'a, 'b, 'static>)>, Error> {
        let span = terminator.span;
        self.updated_locals
            .extend(self.state.place_tys.iter_indices());
        self.record_updated_types(span)?;
        while let Some(statement) = self.statements.next() {
            self.run_statement(statement)?;
        }
        self.run_terminator(terminator)
    }

    /// Deallocate every local that needs it.
    fn storage_dead_remaining_locals(&mut self, span: Span) -> Result<(), Error> {
        let locals: Vec<_> = self.state.place_tys.iter_indices().collect();
        for local in locals.into_iter().rev() {
            self.run_statement(Statement::new(span, StatementKind::StorageDead(local)))?;
        }
        Ok(())
    }

    fn prepare_inputs(
        &mut self,
        span: Span,
        value: &mut impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_input_places(body.locals, |place, access| {
            self.prepare_place_for_access(span, place, access)
        })?;
        value.visit_input_places(body.locals, |place, _| self.reset_place_types(span, place))?;
        Ok(())
    }
    fn write_moved_out_inputs(
        &mut self,
        span: Span,
        value: &mut impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_input_places(body.locals, |place, access| -> Result<(), Error> {
            match access {
                PlaceAccess::Move => {
                    self.ensure_can_project(span, place)?;
                    self.set_place_type(span, place, Ty::moved_out())?;
                }
                PlaceAccess::Drop => {
                    self.ensure_can_project(span, place)?;
                    self.set_place_type(span, place, Ty::bottom())?;
                }
                _ => {}
            }
            Ok(())
        })
    }

    fn prepare_outputs(
        &mut self,
        span: Span,
        value: &mut impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_output_places(body.locals, |place, access| -> Result<(), Error> {
            self.prepare_place_for_access(span, place, access)?;
            if let Some(local) = place.as_local() {
                self.state.initialized_locals[local] = true;
            }
            Ok(())
        })?;
        value.visit_output_places(body.locals, |place, _| self.reset_place_types(span, place))
    }

    fn run_statement(&mut self, mut st: Statement) -> Result<(), Error> {
        let span = st.span;
        let result = self.run_statement_kind(span, &mut st.kind);
        self.push_statement(st);
        result?;
        self.state.prune();
        self.record_updated_types(span)
    }

    fn run_statement_kind(&mut self, span: Span, st: &mut StatementKind) -> Result<(), Error> {
        if let StatementKind::Assign(dest, rvalue) = st {
            // Keep the declared result type before preparing places replaces their type annotations.
            let assignment_ty = dest.ty().clone();
            let live_regions = rvalue.collect_regions();
            self.prepare_inputs(span, rvalue)?;
            let rvalue_ty = self.with_live_lifetimes(span, &live_regions, |this| {
                this.type_of_rvalue(span, rvalue, &assignment_ty)
            })?;
            // The computed value is outside the state while preparing the destination; keep its
            // lifetimes live until it has been stored.
            return self.with_live_lifetimes(span, &rvalue_ty.collect_regions(), |this| {
                let (_, rvalue) = st.as_assign_mut().unwrap();
                this.write_moved_out_inputs(span, rvalue)?;
                this.prepare_outputs(span, st)?;
                let (dest, _) = st.as_assign_mut().unwrap();
                this.set_place_type(span, dest, rvalue_ty)?;
                Ok(())
            });
        }
        self.prepare_inputs(span, st)?;
        self.write_moved_out_inputs(span, st)?;
        self.prepare_outputs(span, st)?;
        match st {
            StatementKind::Assign(..) => {
                unreachable!()
            }
            StatementKind::Borrowck(statement) => match statement {
                BorrowckStatement::LifetimeStart(region) => {
                    self.state.region_graph.add_node(region.clone());
                    self.state.live_lifetimes.insert(region.clone());
                }
                BorrowckStatement::LifetimeEnd(region) => {
                    self.end_lifetime(span, region)?;
                }
                BorrowckStatement::NowOutlives(longer, shorter) => {
                    self.require_outlives(span, longer, shorter)?;
                }
                BorrowckStatement::SetType(constraint) => {
                    let PlaceTypeConstraint { place, .. } = &*constraint;
                    self.check_wf(span, place)?;
                    let place_ty = self.type_of_place(span, place)?;
                    self.check_type_constraint(span, &place_ty, constraint)?;
                    if constraint.variance.covariantly_constrained() {
                        self.set_place_type(span, place, constraint.ty.clone())?;
                    }
                }
                BorrowckStatement::SetOutlives(pred) => {
                    self.check_wf(span, pred)?;
                    self.typecheck(span).require_outlives(&pred.0, &pred.1)?;
                }
                BorrowckStatement::FakeRead(_) => {}
            },

            StatementKind::StorageDead(local_id) => {
                self.state.deallocate(*local_id);
            }
            StatementKind::StorageLive(local_id) => {
                self.state.initialized_locals[*local_id] = false;
                let place = self.body.locals.place_for_var(*local_id);
                self.set_place_type(span, &place, Ty::moved_out())?;
            }
            StatementKind::Assert { .. } => {
                return Err(Error::unsupported(
                    "borrow-checking is incompatible with --reconstruct-asserts and --reconstruct-fallible-operations",
                ));
            }
            // FIXME(completeness): check that the selected variant can be set
            StatementKind::SetDiscriminant(..) => {}
            // FIXME(completeness): Check that the place can be evaluated
            StatementKind::PlaceMention(..) => {}
            StatementKind::Nop => {}
        }
        Ok(())
    }

    /// Return a context for each successor.
    fn run_terminator(
        &mut self,
        terminator: &mut Terminator,
    ) -> Result<Vec<(BlockId, BorrowCheckCtxt<'a, 'b, 'static>)>, Error> {
        let span = terminator.span;
        let outgoing = 'a: {
            if let TerminatorKind::Call { call, dest, .. } = &mut terminator.kind {
                // Call is more involved: we must evaluate the output type before writing
                // `MovedOut` to the moved-out-of places.
                let live_regions = call.func.collect_regions();
                let expected_ty = dest.ty().clone();
                self.prepare_inputs(span, call)?;
                let output_ty = self.with_live_lifetimes(span, &live_regions, |this| {
                    this.type_of_call_output(span, call, &expected_ty)
                })?;
                let output_ty_regions = output_ty.collect_regions();
                self.with_live_lifetimes(span, &output_ty_regions, |this| {
                    this.write_moved_out_inputs(span, call)
                })?;
                let mut normal = self.fork();
                let unwind = self.fork();
                if output_ty.is_never() {
                    normal.state.reachable = false;
                }
                // Just like for Assign, preparing the destination must not invalidate the result
                // waiting to be stored.
                normal.with_live_lifetimes(span, &output_ty_regions, |normal| {
                    normal.prepare_outputs(span, &mut terminator.kind)?;
                    let TerminatorKind::Call { dest, .. } = &terminator.kind else {
                        unreachable!()
                    };
                    normal.set_place_type(span, dest, output_ty)?;
                    Ok(())
                })?;
                break 'a vec![normal, unwind];
            }
            self.prepare_inputs(span, &mut terminator.kind)?;
            match &terminator.kind {
                // Check drops before bottoming out the place, just like we do for call arguments.
                // Both normal and unwind paths see the place as bottomed-out.
                TerminatorKind::Drop {
                    kind,
                    place,
                    fn_ptr,
                    ..
                } => {
                    if !matches!(kind, DropKind::Precise) {
                        return Err(Error::unsupported("conditional drops"));
                    }
                    let live_regions = fn_ptr.collect_regions();
                    self.with_live_lifetimes(span, &live_regions, |this| {
                        this.typecheck(span)
                            .check_drop_glue_call(place, fn_ptr)
                            .ignore_missing(())
                    })?;
                }
                TerminatorKind::DropEmptyBox { place, .. } => {
                    let ty = self.type_of_place(span, place)?;
                    let Some(tref) = ty.skip_loans().as_adt().filter(|tref| tref.is_box()) else {
                        return Err(Error::borrow_check(
                            "tried to DropEmptyBox an uninitialized Box",
                        ));
                    };
                    let empty_box = TyKind::Adt(
                        tref.clone(),
                        Some(AdtOverride {
                            variant: None,
                            field_types: [Ty::bottom()].into_iter().collect(),
                        }),
                    )
                    .into_ty();
                    self.ensure_subtype(span, &ty, &empty_box)?;
                }
                _ => {}
            }
            self.write_moved_out_inputs(span, &mut terminator.kind)?;
            match &mut terminator.kind {
                TerminatorKind::Goto { .. } => vec![self.fork()],
                TerminatorKind::Call { .. } => unreachable!(),
                TerminatorKind::Panic { .. } => vec![self.fork()],
                TerminatorKind::Drop { .. } | TerminatorKind::DropEmptyBox { .. } => {
                    vec![self.fork(), self.fork()]
                }
                TerminatorKind::Assert { .. } => {
                    // FIXME(completeness): check that the condition is a boolean
                    vec![self.fork(), self.fork()]
                }
                TerminatorKind::Switch { data, branches } => {
                    let mut branch_states = branches.map_ref(|_| self.fork());
                    // Refine the types if the scrutinee gives us flow-sensitive information.
                    match &data.scrutinee {
                        // We learn the active variants of enums.
                        SwitchScrutinee::Discriminant(place) => {
                            let enum_ty = self.type_of_place(span, place)?;
                            let TyKind::Adt(type_ref, adt_override) = enum_ty.kind() else {
                                return Err(Error::malformed("matched place is not an ADT"));
                            };
                            let Some(type_decl) =
                                self.body.ctx.translated.type_decls.get(type_ref.id)
                            else {
                                return Err(Error::malformed(
                                    "matched enum declaration is missing",
                                ));
                            };
                            let TypeDeclKind::Enum(variants) = &type_decl.kind else {
                                return Err(Error::malformed("matched place is not an enum"));
                            };

                            let mut variants_by_branch: IndexVec<BranchId, HashSet<VariantId>> =
                                branches.map_ref(|_| HashSet::new());
                            let mut covered_variants = HashSet::new();
                            for (value, branch_id) in &data.branches {
                                let ConstantExprKind::Discriminant(_, variant) = value.kind()
                                else {
                                    return Err(Error::malformed(
                                        "enum match contains a non-discriminant value",
                                    ));
                                };
                                variants_by_branch[*branch_id].insert(*variant);
                                covered_variants.insert(*variant);
                            }
                            if let Some(fallback) = data.fallback {
                                variants_by_branch[fallback].extend(
                                    variants
                                        .indices()
                                        .filter(|variant| !covered_variants.contains(variant)),
                                );
                            }

                            for (branch_id, branch_state) in branch_states.iter_mut_enumerated() {
                                if let Some(variant) = adt_override.as_ref().and_then(|o| o.variant)
                                {
                                    if variants_by_branch[branch_id].contains(&variant) {
                                        // The known-active variant is among the variants that lead
                                        // to this branch; nothing to do, and we keep the existing
                                        // overrides.
                                        continue;
                                    }
                                    // This branch will not be taken.
                                    branch_state.state.reachable = false;
                                }
                                if let Ok(&variant) =
                                    variants_by_branch[branch_id].iter().exactly_one()
                                {
                                    // Record that the variant is known in this branch.
                                    branch_state.set_place_type(
                                        span,
                                        place,
                                        TyKind::Adt(
                                            type_ref.clone(),
                                            Some(AdtOverride {
                                                variant: Some(variant),
                                                field_types: IndexMap::new(),
                                            }),
                                        )
                                        .into_ty(),
                                    )?;
                                }
                            }
                        }
                        // We can turn `MaybeMovedOut T` to `T` when switching on a drop flag.
                        SwitchScrutinee::Value(
                            Operand::Copy(flag_place, _) | Operand::Move(flag_place),
                        ) if let Some(flag) = flag_place.as_local()
                            && let Some(place) = &self.body.locals[flag].drop_flag_for
                            && let Some((true_branch, false_branch)) = data.as_if()
                            && true_branch != false_branch =>
                        {
                            let ty = self.type_of_place(span, place)?;
                            if let TyKind::MaybeMovedOut(ty) = ty.kind() {
                                branch_states[true_branch].set_place_type(
                                    span,
                                    place,
                                    ty.clone(),
                                )?;
                                branch_states[false_branch].set_place_type(
                                    span,
                                    place,
                                    Ty::moved_out(),
                                )?;
                            }
                        }
                        SwitchScrutinee::Value(_) => {}
                    };

                    branch_states.into_iter().collect()
                }
                TerminatorKind::Return => {
                    if self.body.is_global_initializer {
                        // Locals in global initializers are also global allocations and may live
                        // forever. So we don't need to deallocate them and only check the return type.
                        let return_place = self.body.locals.return_place();
                        let return_ty = self.body.return_state.type_of_local(LocalId::ZERO);
                        self.set_place_subtype(span, &return_place, return_ty)?;
                    } else {
                        self.transition_to(span, &self.body.return_state)?;
                    }
                    Vec::new()
                }
                TerminatorKind::UnwindResume => {
                    // Rustc isn't consistent with `StorageDead` on unwind paths.
                    self.storage_dead_remaining_locals(span)?;
                    self.transition_to(span, &self.body.panic_state)?;
                    Vec::new()
                }
                TerminatorKind::UndefinedBehavior => {
                    if self.state.reachable {
                        return Err(Error::borrow_check("reached an unreachable block"));
                    }
                    Vec::new()
                }
                TerminatorKind::UnwindTerminate => Vec::new(),
                TerminatorKind::InlineAsm { .. } => {
                    return Err(Error::unsupported("inline assembly"));
                }
            }
        };
        let mut outgoing = terminator.targets().into_iter().zip(outgoing).collect_vec();
        for (target, edge) in &mut outgoing {
            if self.body.block_kinds[*target] != UnwindKind::Regular {
                // FIXME(completeness): we don't error when reaching `UndefinedBehavior` on unwind
                // paths, because these are added for calls that are known not to unwind, e.g. some
                // intrinsics.
                edge.state.reachable = false;
            }
            edge.updated_locals
                .extend(self.updated_locals.iter().copied());
            edge.state.prune();
            edge.record_updated_types(span)?;
        }
        Ok(outgoing)
    }
}

/// Renumber the body regions in order of occurrence, without identifying distinct regions.
/// Returns the number of body regions used.
fn renumber_body_regions(body: &mut ExprBody) -> usize {
    #[derive(Default, Visitor)]
    struct RenumberRegions {
        regions: HashMap<RegionId, RegionId>,
    }

    impl VisitAstMut for RenumberRegions {
        fn enter_region(&mut self, region: &mut Region) {
            if let Region::Body(id) = region {
                let next = RegionId::new(self.regions.len());
                *id = *self.regions.entry(*id).or_insert(next);
            }
        }
    }

    RenumberRegions::default()
        .visit_by_val_infallible(body)
        .regions
        .len()
}

/// Remove borrow-checking statements that repeat facts already known.
fn deduplicate_borrowck_statements(body: &mut ExprBody) {
    for block in &mut body.body {
        let mut lifetime_liveness: HashMap<Region, bool> = HashMap::new();
        let mut local_types: IndexMap<LocalId, Ty> = IndexMap::new();
        let mut outlives: HashSet<(Region, Region)> = HashSet::new();
        for statement in &mut block.statements {
            let redundant = match &mut statement.kind {
                StatementKind::Borrowck(BorrowckStatement::LifetimeStart(region)) => {
                    lifetime_liveness.insert(region.clone(), true) == Some(true)
                }
                StatementKind::Borrowck(BorrowckStatement::LifetimeEnd(region)) => {
                    // Ending a lifetime can change types that mention it. The trace normally
                    // records these changes explicitly, but don't rely on that here.
                    local_types
                        .retain(|_, ty: &mut Ty| !ty.collect_regions().iter().any(|r| r == region));
                    lifetime_liveness.insert(region.clone(), false) == Some(false)
                }
                StatementKind::Borrowck(BorrowckStatement::NowOutlives(longer, shorter)) => {
                    longer == shorter || !outlives.insert((longer.clone(), shorter.clone()))
                }
                StatementKind::Borrowck(BorrowckStatement::SetType(PlaceTypeConstraint {
                    place,
                    ty,
                    ..
                })) => {
                    if let PlaceKind::Local(local) = place.kind {
                        local_types.insert(local, ty.clone()).as_deref() == Some(ty)
                    } else {
                        // We don't bother handling subplace type changes.
                        if let Some(local) = place.local_id() {
                            local_types.remove(local);
                        }
                        false
                    }
                }
                StatementKind::StorageLive(local) => {
                    local_types.insert(*local, Ty::moved_out());
                    false
                }
                kind => {
                    kind.visit_accessed_places(&body.locals, |place, access| -> Result<(), !> {
                        if !matches!(
                            access,
                            PlaceAccess::Copy
                                | PlaceAccess::ReadDiscriminant
                                | PlaceAccess::Mention
                        ) && let Some(local) = place.local_id()
                        {
                            local_types.remove(local);
                        }
                        Ok(())
                    })
                    .unwrap();
                    false
                }
            };
            if redundant {
                statement.kind = StatementKind::Nop;
            }
        }
    }
}
