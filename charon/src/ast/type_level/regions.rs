use crate::ast::*;
use derive_generic_visitor::*;
use enum_as_inner::EnumAsInner;
use serde_state::{DeserializeState, SerializeState};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[derive(EnumAsInner)]
#[derive(SerializeState, DeserializeState, Drive, DriveMut, DriveTwo)]
#[cfg_attr(feature = "charon_on_charon", charon::variants_prefix("R"))]
pub enum Region {
    /// Region variable. See `DeBruijnVar` for details.
    Var(RegionDbVar),
    /// The least upper bound, in the outlives ordering, of the regions in this type.
    /// `'lub<T>: 'a` is equivalent to `T: 'a`.
    Lub(Ty),
    /// Static region
    Static,
    /// Body-local region, considered existentially-bound at the level of a body.
    Body(RegionId),
    /// Erased region
    Erased,
}

impl Region {
    /// Given a region that's already "normalized" in the sense of outlives bounds (i.e. `'lub<T>`,
    /// `'lub<T::Item>`, or a normal Rust region), returns the best strict lower bound we can
    /// deduce without knowing more facts, if we can represent it. This actually just computes the
    /// case `'lub<T::Item>: 'lub<T>` explained in
    /// https://github.com/rust-lang/project-assumptions-on-binders/issues/68.
    pub fn lower_bound(&self) -> Option<Self> {
        let Region::Lub(ty) = self else {
            return None;
        };
        let (proof, args) = match ty.kind() {
            TyKind::TraitType(proof, _, args) => (proof, args),
            TyKind::TypeVar(_) => return None,
            _ => panic!("expected a normalized region"),
        };
        let mut components = SeqHashSet::new();
        for args in [&proof.trait_decl_ref.generics, args] {
            components.extend(args.regions.iter().cloned());
            for ty in &args.types {
                // FIXME: bit of a hack, remove when we have intersection lifetimes.
                components.extend(
                    OutlivesPred(Region::Lub(ty.clone()), Region::Static)
                        .normalize()
                        .map(|pred| pred.0),
                );
            }
        }
        components.shift_remove(&Region::Static);
        match components.len() {
            0 => Some(Region::Static),
            1 => components.into_iter().next(),
            // We can't represent intersection lifetimes.
            _ => None,
        }
    }
}
