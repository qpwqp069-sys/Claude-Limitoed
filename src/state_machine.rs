//! Машина состояний (State Machine) маскота с приоритетами и временными реакциями.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MascotState {
    Idle,
    Walk,
    Sit,
    Eat,
    Action,
    Happy,
    Sleep,
    Panic,
    Tired,
    Portal,
    Scold,
    Guard,
    Curious,
}

impl MascotState {
    pub const ALL: &'static [MascotState] = &[
        MascotState::Idle,
        MascotState::Walk,
        MascotState::Sit,
        MascotState::Eat,
        MascotState::Action,
        MascotState::Happy,
        MascotState::Sleep,
        MascotState::Panic,
        MascotState::Tired,
        MascotState::Portal,
        MascotState::Scold,
        MascotState::Guard,
        MascotState::Curious,
    ];

    #[allow(dead_code)]
    pub fn key(self) -> &'static str {
        match self {
            MascotState::Idle => "idle",
            MascotState::Walk => "walk",
            MascotState::Sit => "sit",
            MascotState::Eat => "eat",
            MascotState::Action => "action",
            MascotState::Happy => "happy",
            MascotState::Sleep => "sleep",
            MascotState::Panic => "panic",
            MascotState::Tired => "tired",
            MascotState::Portal => "portal",
            MascotState::Scold => "scold",
            MascotState::Guard => "guard",
            MascotState::Curious => "curious",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            MascotState::Idle => "Покой (Idle)",
            MascotState::Walk => "Прогулка (Walk)",
            MascotState::Sit => "Сидит на окне (Sit)",
            MascotState::Eat => "Перекус (Eat)",
            MascotState::Action => "Действие / Прыжок (Action)",
            MascotState::Happy => "Радость / Поглаживание (Happy)",
            MascotState::Sleep => "Сон (Sleep)",
            MascotState::Panic => "Паника / Нагрузка (Panic)",
            MascotState::Tired => "Одышка / RAM, GPU, Диск (Tired)",
            MascotState::Portal => "Портал появления (Portal)",
            MascotState::Scold => "Злится / Ругается (Scold)",
            MascotState::Guard => "Рыцарь / Без пароля не пущу! (Guard)",
            MascotState::Curious => "Заинтересованный (Curious)",
        }
    }

    pub fn interval_ms(self) -> u64 {
        match self {
            MascotState::Idle => 160,
            MascotState::Walk => 110,
            MascotState::Sit => 190,
            MascotState::Eat => 110,
            MascotState::Action => 95,
            MascotState::Happy => 115,
            MascotState::Sleep => 220,
            MascotState::Panic => 75,
            MascotState::Tired => 180,
            MascotState::Portal => 95,
            MascotState::Scold => 95,
            MascotState::Guard => 145,
            MascotState::Curious => 165,
        }
    }
}

pub struct StateMachine {
    pub current: MascotState,
    pub cpu_panic: bool,
    pub ram_high: bool,
    pub gpu_high: bool,
    pub disk_tired: bool,
    pub is_walking: bool,
    pub is_sitting: bool,
    pub is_sleeping: bool,
    pub manual_override: Option<MascotState>,
    transient: Option<(MascotState, Instant)>,
}

impl StateMachine {
    pub fn new() -> Self {
        Self {
            current: MascotState::Idle,
            cpu_panic: false,
            ram_high: false,
            gpu_high: false,
            disk_tired: false,
            is_walking: false,
            is_sitting: false,
            is_sleeping: false,
            manual_override: None,
            transient: None,
        }
    }

    pub fn trigger_transient(&mut self, state: MascotState, duration_ms: u64) {
        self.manual_override = None;
        if state != MascotState::Sleep {
            self.is_sleeping = false;
        }
        self.transient = Some((state, Instant::now() + Duration::from_millis(duration_ms)));
        self.evaluate();
    }

    pub fn set_manual_override(&mut self, state: Option<MascotState>) {
        self.manual_override = state;
        if state.is_none() {
            self.transient = None;
            self.is_sleeping = false;
        }
        self.evaluate();
    }

    pub fn set_system_flags(
        &mut self,
        cpu_panic: bool,
        ram_high: bool,
        gpu_high: bool,
        disk_tired: bool,
    ) {
        self.cpu_panic = cpu_panic;
        self.ram_high = ram_high;
        self.gpu_high = gpu_high;
        self.disk_tired = disk_tired;
        self.evaluate();
    }

    pub fn set_walking(&mut self, walking: bool) {
        self.is_walking = walking;
        if walking {
            self.is_sleeping = false;
        }
        self.evaluate();
    }

    pub fn set_sitting(&mut self, sitting: bool) {
        self.is_sitting = sitting;
        if sitting {
            self.is_walking = false;
        }
        self.evaluate();
    }

    pub fn set_sleeping(&mut self, sleeping: bool) {
        self.is_sleeping = sleeping;
        if sleeping {
            self.is_walking = false;
        }
        self.evaluate();
    }

    pub fn resolve(&mut self) -> MascotState {
        if let Some(ov) = self.manual_override {
            return ov;
        }
        if let Some((st, until)) = self.transient {
            if Instant::now() < until {
                return st;
            }
            self.transient = None;
        }
        if self.cpu_panic {
            return MascotState::Panic;
        }
        if self.is_sleeping {
            return MascotState::Sleep;
        }
        if self.is_walking {
            return MascotState::Walk;
        }
        if self.is_sitting {
            return MascotState::Sit;
        }
        if self.ram_high || self.gpu_high || self.disk_tired {
            return MascotState::Tired;
        }
        MascotState::Idle
    }

    /// Возвращает true, если состояние изменилось.
    pub fn evaluate(&mut self) -> bool {
        let next = self.resolve();
        if next != self.current {
            self.current = next;
            true
        } else {
            false
        }
    }
}
