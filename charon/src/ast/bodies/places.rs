//! Implements expressions: paths, operands, rvalues, lvalues
use crate::ast::*;
use derive_generic_visitor::{Drive, DriveMut, DriveTwo};
use enum_as_inner::EnumAsInner;
use serde_state::{DeserializeState, SerializeState};

#[derive(Debug, Clone, PartialEq, Eq)]
#[derive(SerializeState, DeserializeState, Drive, DriveMut, DriveTwo)]
#[serde_state(state_implements = DedupSerializerState)] // Avoid corecursive impls due to perfect derive
pub struct Place {
    pub kind: PlaceKind,
    pub ty: Ty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[derive(EnumAsInner)]
#[derive(SerializeState, DeserializeState, Drive, DriveMut, DriveTwo)]
#[cfg_attr(feature = "charon_on_charon", charon::variants_prefix("Place"))]
pub enum PlaceKind {
    /// A local variable in a function body.
    Local(LocalId),
    /// A subplace of a place.
    Projection(Box<Place>, ProjectionElem),
    /// A global (const or static).
    /// Not present in MIR; introduced in [simplify_constants.rs].
    Global(GlobalDeclRef),
}

/// Projects a place to a subplace.
#[derive(Debug, Clone, PartialEq, Eq)]
#[derive(EnumAsInner)]
#[derive(SerializeState, DeserializeState, Drive, DriveMut, DriveTwo)]
pub enum ProjectionElem {
    /// Dereference a shared/mutable reference, a box, or a raw pointer.
    Deref,
    /// Project to the field of an ADT (struct, union, or enum).
    Field(Option<VariantId>, FieldId),
    /// A built-in pointer (a reference, raw pointer, or `Box`) in Rust is always a fat pointer: it
    /// contains an address and metadata for the pointed-to place. This metadata is empty for sized
    /// types, it's the length for slices, and the vtable for `dyn Trait`.
    ///
    /// We consider such pointers to be like a struct with two fields; this represent access to the
    /// metadata "field".
    PtrMetadata,
    /// MIR imposes that the argument to an index projection be a local variable, meaning
    /// that even constant indices into arrays are let-bound as separate variables.
    /// We **eliminate** this variant in a micro-pass for LLBC.
    #[cfg_attr(feature = "charon_on_charon", charon::rename("ProjIndex"))]
    Index {
        offset: Box<Operand>,
        from_end: bool,
    },
    /// Take a subslice of a slice or array. If `from_end` is `true` this is
    /// `slice[from..slice.len() - to]`, otherwise this is `slice[from..to]`.
    /// We **eliminate** this variant in a micro-pass for LLBC.
    Subslice {
        from: Box<Operand>,
        to: Box<Operand>,
        from_end: bool,
    },
    /// For a place `p`, `p.offset(n)` is the place located `n` bytes after `p`, where `n` is a
    /// signed or unsigned integer. This projection may go out of bounds of the original place, e.g.
    /// if we initially had a `*const T` pointing into an array. If `in_bounds` is `true` the offset
    /// must not overflow and must stay within the original allocation, otherwise it uses wrapping
    /// arithmetic around the address space and may go outside the allocation (just like
    /// `<*const T>::offset` vs `<*const T>::wrapping_offset`).
    ///
    /// An offset may change the type of the place, like a transmute: `ty` is the type of the
    /// resulting place, which is `T: Sized` as proven by `ty_is_sized`.
    Offset {
        bytes: Box<Operand>,
        in_bounds: bool,
        ty: Ty,
        ty_is_sized: Option<TraitRef>,
    },
}

/// Error raised when trying to create a projected place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectError {
    /// The crate is missing information we need.
    MissingItem,
    /// This projection is never valid.
    InvalidProjection,
    /// Trying to `project_mut` but the projected type isn't constrainted enough by the current one
    /// that it can be modified, e.g. `PtrMetadata` projection.
    CannotMutate,
    /// Trying to project into a moved-out value.
    ProjectMovedOut,
    /// Trying to project into the bottom type.
    ProjectBottom,
    /// Trying to project into a mutable loan.
    ProjectMutLoan,
    /// Trying to project a field of a variant that is not known to be active.
    InactiveVariant,
    /// An unknown-index override can't be projected through.
    UnknownIndexOverride,
}

impl Place {
    pub fn new(local_id: LocalId, ty: Ty) -> Place {
        Place {
            kind: PlaceKind::Local(local_id),
            ty,
        }
    }

    pub fn new_global(global: GlobalDeclRef, ty: Ty) -> Place {
        Place {
            kind: PlaceKind::Global(global),
            ty,
        }
    }

    pub fn ty(&self) -> &Ty {
        &self.ty
    }

    /// Whether this place corresponds to a local variable without any projections.
    pub fn is_local(&self) -> bool {
        self.as_local().is_some()
    }

    /// If this place corresponds to an unprojected local, return the variable id.
    pub fn as_local(&self) -> Option<LocalId> {
        self.kind.as_local().copied()
    }

    pub fn as_projection(&self) -> Option<(&Self, &ProjectionElem)> {
        self.kind.as_projection().map(|(pl, pj)| (pl.as_ref(), pj))
    }

    #[deprecated(note = "use `local_id` instead")]
    pub fn var_id(&self) -> Option<LocalId> {
        self.local_id()
    }
    pub fn local_id(&self) -> Option<LocalId> {
        match &self.kind {
            PlaceKind::Local(var_id) => Some(*var_id),
            PlaceKind::Projection(subplace, _) => subplace.local_id(),
            PlaceKind::Global(_) => None,
        }
    }
    pub fn global_base(&self) -> Option<&GlobalDeclRef> {
        match &self.kind {
            PlaceKind::Local(..) => None,
            PlaceKind::Projection(subplace, _) => subplace.global_base(),
            PlaceKind::Global(gref) => Some(gref),
        }
    }

    pub fn project(self, elem: ProjectionElem, ty: Ty) -> Self {
        Self {
            kind: PlaceKind::Projection(Box::new(self), elem),
            ty,
        }
    }

    pub fn project_auto_ty(
        self,
        krate: &TranslatedCrate,
        proj: ProjectionElem,
    ) -> Result<Self, ProjectError> {
        Ok(Place {
            ty: proj.project_type(krate, &self.ty)?,
            kind: PlaceKind::Projection(Box::new(self), proj),
        })
    }

    /// Dereferences the place. Panics if the type cannot be dereferenced.
    pub fn deref(self) -> Place {
        use TyKind::*;
        let proj_ty = match self.ty.kind() {
            Ref(_, _, ty, _) | RawPtr(ty, _) => ty.clone(),
            Adt(tref, _) if tref.is_box() => tref.generics.types[0].clone(),
            Adt(..)
            | TypeVar(_)
            | Scalar(_)
            | Never
            | MovedOut
            | MaybeMovedOut(_)
            | Bottom
            | Loan(..)
            | Reserved(..)
            | TwoPhaseLoan { .. }
            | TraitType(..)
            | DynTrait(..)
            | FnPtr(..)
            | FnDef(..)
            | PtrMetadata(..)
            | Array(..)
            | Slice(..)
            | Pattern(..)
            | Error(..) => {
                panic!("internal type error")
            }
        };
        Place {
            ty: proj_ty,
            kind: PlaceKind::Projection(Box::new(self), ProjectionElem::Deref),
        }
    }

    /// Iterate over the subplaces of this place, starting with the place itself.
    pub fn subplaces(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |place| Some(place.as_projection()?.0))
    }

    /// Compare places without comparing their types, which may differ due to e.g. body lifetimes.
    pub fn same_place(&self, other: &Self) -> bool {
        match (&self.kind, &other.kind) {
            (PlaceKind::Local(left), PlaceKind::Local(right)) => left == right,
            (PlaceKind::Global(left), PlaceKind::Global(right)) => left == right,
            (PlaceKind::Projection(left, left_proj), PlaceKind::Projection(right, right_proj)) => {
                left_proj == right_proj && left.same_place(right)
            }
            _ => false,
        }
    }

    /// Whether `self` is the same place as, or a projection of, `parent`.
    pub fn is_subplace(&self, parent: &Self) -> bool {
        self.subplaces().any(|place| place.same_place(parent))
    }

    pub fn projections(&self) -> impl Iterator<Item = &ProjectionElem> {
        self.subplaces()
            .filter_map(|place| Some(place.as_projection()?.1))
    }
}

impl ProjectionElem {
    /// Compute the type obtained when applying the current projection to a place of type `ty`.
    pub fn project_type(&self, krate: &TranslatedCrate, ty: &Ty) -> Result<Ty, ProjectError> {
        use ProjectionElem::*;
        match ty.kind() {
            TyKind::Loan(_, _, kind) if kind.is_unique() => {
                return Err(ProjectError::ProjectMutLoan);
            }
            // Loans have the same projections as the type they contain.
            TyKind::Loan(_, inner, _) => return self.project_type(krate, inner),
            TyKind::TwoPhaseLoan { current, .. } => return self.project_type(krate, current),
            TyKind::MovedOut | TyKind::MaybeMovedOut(_) => {
                return Err(ProjectError::ProjectMovedOut);
            }
            TyKind::Bottom => return Err(ProjectError::ProjectBottom),
            _ => (),
        }
        Ok(match self {
            Deref => {
                use TyKind::*;
                match ty.kind() {
                    Ref(_, _, ty, _) | RawPtr(ty, _) => ty.clone(),
                    Adt(tref, adt_override) if tref.is_box() => adt_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.field_types.get(FieldId::ZERO))
                        .unwrap_or(&tref.generics.types[0])
                        .clone(),
                    Adt(..)
                    | TypeVar(_)
                    | Scalar(_)
                    | Never
                    | MovedOut
                    | MaybeMovedOut(_)
                    | Bottom
                    | Loan(..)
                    | Reserved(..)
                    | TwoPhaseLoan { .. }
                    | TraitType(..)
                    | DynTrait(..)
                    | Array(..)
                    | Slice(..)
                    | FnPtr(..)
                    | FnDef(..)
                    | PtrMetadata(..)
                    | Pattern(..)
                    | Error(..) => {
                        return Err(ProjectError::InvalidProjection);
                    }
                }
            }
            Field(variant_id, field_id) => {
                let (tref, adt_override) =
                    ty.kind().as_adt().ok_or(ProjectError::InvalidProjection)?;
                if let Some(adt_override) = adt_override
                    && let Some(active_variant) = adt_override.variant
                    && let Some(projected_variant) = *variant_id
                    && active_variant != projected_variant
                {
                    return Err(ProjectError::InactiveVariant);
                }
                let type_decl = krate
                    .type_decls
                    .get(tref.id)
                    .ok_or(ProjectError::MissingItem)?;
                use TypeDeclKind::*;
                match &type_decl.kind {
                    Struct(fields) | Union(fields) => {
                        if variant_id.is_some() {
                            return Err(ProjectError::InvalidProjection);
                        };
                        if let Some(ty) = adt_override
                            .as_ref()
                            .and_then(|adt_override| adt_override.field_types.get(*field_id))
                        {
                            ty.clone()
                        } else {
                            fields
                                .get(*field_id)
                                .ok_or(ProjectError::InvalidProjection)?
                                .ty
                                .clone()
                                .substitute(&tref.generics)
                        }
                    }
                    Enum(variants) => {
                        let variant_id = (*variant_id).ok_or(ProjectError::InvalidProjection)?;
                        let variant = variants
                            .get(variant_id)
                            .ok_or(ProjectError::InvalidProjection)?;
                        if let Some(adt_override) = adt_override
                            && let Some(ty) = adt_override.field_types.get(*field_id)
                        {
                            assert_eq!(adt_override.variant, Some(variant_id));
                            ty.clone()
                        } else {
                            variant
                                .fields
                                .get(*field_id)
                                .ok_or(ProjectError::InvalidProjection)?
                                .ty
                                .clone()
                                .substitute(&tref.generics)
                        }
                    }
                    Opaque | Alias(_) | Error(_) => {
                        return Err(ProjectError::InvalidProjection);
                    }
                }
            }
            PtrMetadata => ty
                .builtin_deref(krate)
                .ok_or(ProjectError::InvalidProjection)?
                .get_ptr_metadata(krate)
                .into_type(),
            Index { .. } => match ty.kind() {
                TyKind::Array(inner, _, _, None) | TyKind::Slice(inner, _, None) => inner.clone(),
                TyKind::Array(_, _, _, Some(_)) | TyKind::Slice(_, _, Some(_)) => {
                    return Err(ProjectError::UnknownIndexOverride);
                }
                _ => return Err(ProjectError::InvalidProjection),
            },
            Subslice { from, to, from_end } => match ty.kind() {
                TyKind::Slice(_, _, None) => ty.clone(),
                TyKind::Array(inner, len, sized, None) => {
                    let lit = |op: &Operand| {
                        op.as_const()
                            .and_then(ConstantExpr::as_usize_literal)
                            .ok_or(ProjectError::InvalidProjection)
                    };
                    let (from, to) = (lit(from)?, lit(to)?);
                    let len = if *from_end {
                        len.as_usize_literal()
                            .and_then(|len| len.checked_sub(from + to))
                            .ok_or(ProjectError::InvalidProjection)?
                    } else {
                        to.checked_sub(from)
                            .ok_or(ProjectError::InvalidProjection)?
                    };
                    Ty::mk_array(inner.clone(), ConstantExpr::mk_usize(len), sized.clone())
                }
                TyKind::Array(_, _, _, Some(_)) | TyKind::Slice(_, _, Some(_)) => {
                    return Err(ProjectError::UnknownIndexOverride);
                }
                _ => return Err(ProjectError::InvalidProjection),
            },
            Offset { ty, .. } => ty.clone(),
        })
    }
}
