use super::*;
use crate::utils::result_to_flow;

/// The kind of access an operation might do on a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PlaceAccess {
    Copy,
    Read,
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

pub(super) trait VisitBorrowckPlaces {
    fn visit_borrowck_places<F, E>(
        &self,
        visitor: &mut AccessedPlacesVisitor<'_, F, E>,
    ) -> ControlFlow<E>
    where
        F: FnMut(&Place, PlaceAccess) -> Result<(), E>;

    /// Visit the places mentioned in this value, along with the kind of access each is under.
    fn visit_accessed_places<E>(
        &self,
        locals: &Locals,
        mut f: impl FnMut(&Place, PlaceAccess) -> Result<(), E>,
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
        &self,
        locals: &Locals,
        mut f: impl FnMut(&Place, PlaceAccess) -> Result<(), E>,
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
        &self,
        locals: &Locals,
        mut f: impl FnMut(&Place, PlaceAccess) -> Result<(), E>,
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

pub(super) struct AccessedPlacesVisitor<'a, F, E> {
    locals: &'a Locals,
    f: &'a mut F,
    access: Option<PlaceAccess>,
    _error: std::marker::PhantomData<fn() -> E>,
}

impl PlaceAccess {
    pub fn is_input(&self) -> bool {
        !matches!(self, PlaceAccess::Write | PlaceAccess::WriteDiscriminant)
    }
}

macro_rules! impl_visit_borrowck_places {
    ($($ty:ty),* $(,)?) => {
        $(
            impl VisitBorrowckPlaces for $ty {
                fn visit_borrowck_places<F, E>(
                    &self,
                    visitor: &mut AccessedPlacesVisitor<'_, F, E>,
                ) -> ControlFlow<E>
                where
                    F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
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
        &self,
        visitor: &mut AccessedPlacesVisitor<'_, F, E>,
    ) -> ControlFlow<E>
    where
        F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
    {
        match self {
            Self::Assign(place, rvalue) => {
                visitor.visit(rvalue)?;
                visitor.visit_with_access(PlaceAccess::Write, place)?;
            }
            Self::SetDiscriminant(place, _) => {
                visitor.visit_with_access(PlaceAccess::WriteDiscriminant, place)?;
            }
            Self::StorageLive(local_id) | Self::StorageDead(local_id) => {
                // StorageLive also frees the old allocation if the local is already live.
                let place = visitor.locals.place_for_var(*local_id);
                visitor.visit_with_access(PlaceAccess::StorageDead, &place)?;
            }
            Self::PlaceMention(place) => {
                visitor.visit_with_access(PlaceAccess::Mention, place)?;
            }
            Self::Borrowck(BorrowckStatement::FakeRead(place)) => {
                visitor.visit_with_access(PlaceAccess::Copy, place)?;
            }
            Self::Borrowck(
                BorrowckStatement::SetPlaceSubtype(place, _)
                | BorrowckStatement::CheckType(PlaceTypeConstraint { place, .. }),
            ) => {
                visitor.visit_with_access(PlaceAccess::Mention, place)?;
            }
            Self::Assert { assert, .. } => visitor.visit(assert)?,
            Self::Borrowck(_) | Self::Nop => {}
        }
        Continue(())
    }
}

impl VisitBorrowckPlaces for TerminatorKind {
    fn visit_borrowck_places<F, E>(
        &self,
        visitor: &mut AccessedPlacesVisitor<'_, F, E>,
    ) -> ControlFlow<E>
    where
        F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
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
            Self::Switch { data, .. } => match &data.scrutinee {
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
        &self,
        visitor: &mut AccessedPlacesVisitor<'_, F, E>,
    ) -> ControlFlow<E>
    where
        F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
    {
        self.kind.visit_borrowck_places(visitor)
    }
}

impl<F, E> Visitor for AccessedPlacesVisitor<'_, F, E> {
    type Break = E;
}

impl<F, E> AccessedPlacesVisitor<'_, F, E>
where
    F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
{
    fn visit_with_access<T: BodyVisitable>(
        &mut self,
        access: PlaceAccess,
        x: &T,
    ) -> ControlFlow<E> {
        let old_access = self.access.replace(access);
        self.visit(x)?;
        self.access = old_access;
        Continue(())
    }

    fn visit_without_access<T: BodyVisitable>(&mut self, x: &T) -> ControlFlow<E> {
        let old_access = self.access.take();
        self.visit(x)?;
        self.access = old_access;
        Continue(())
    }
}

impl<F, E> VisitBody for AccessedPlacesVisitor<'_, F, E>
where
    F: FnMut(&Place, PlaceAccess) -> Result<(), E>,
{
    fn visit_call(&mut self, call: &Call) -> ControlFlow<E> {
        self.visit(&call.func)?;
        for arg in &call.args {
            self.visit(arg)?;
        }
        Continue(())
    }

    fn visit_rvalue(&mut self, x: &Rvalue) -> ControlFlow<E> {
        match x {
            Rvalue::Ref {
                place,
                kind,
                lifetime,
                ptr_metadata,
                ..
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

    fn visit_operand(&mut self, operand: &Operand) -> ControlFlow<E> {
        match operand {
            Operand::Copy(place, _) => self.visit_with_access(PlaceAccess::Copy, place),
            Operand::Read(place) => self.visit_with_access(PlaceAccess::Read, place),
            Operand::Move(place) => self.visit_with_access(PlaceAccess::Move, place),
            Operand::Const(_) => self.visit_inner(operand),
        }
    }

    fn visit_place(&mut self, mut place: &Place) -> ControlFlow<E> {
        let access = self
            .access
            .clone()
            .unwrap_or_else(|| panic!("visited place without access: {place:?}"));
        result_to_flow((self.f)(place, access))?;
        // Don't visit the subplaces.
        while let PlaceKind::Projection(subplace, proj) = &place.kind {
            self.visit_without_access(proj)?;
            place = subplace;
        }
        Continue(())
    }
}
