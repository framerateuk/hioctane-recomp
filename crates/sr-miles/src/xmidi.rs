//! Miles AIL 3's XMIDI sequencer, ported from the swfans/swars rewrite of AIL 3.x
//! (`bfsoundlib/src/mssxmidi.c`, GPL-3.0-or-later), with the parts that rewrite disables
//! restored from AIL's documented behaviour: XMIDI FOR / NEXT loops (controllers 116 /
//! 117) and the driver's timbre-set installation from a sequence's TIMB chunk.
//!
//! Driven by [`Driver::serve`] at the MDI service rate (Hi-Octane: 120 Hz). Messages go
//! to the real `.MDI` driver ([`crate::mdi::Mdi`]) through its MIDI_data buffer, flushed
//! at least once per service tick, as AIL does. Callbacks into the game (trigger
//! callbacks, XMIDI controller 119) are queued in [`Driver::triggers`] for the host.

use crate::mdi::Mdi;

pub const SEQ_FREE: u32 = 1;
pub const SEQ_DONE: u32 = 2;
pub const SEQ_PLAYING: u32 = 4;
pub const SEQ_STOPPED: u32 = 8;
pub const SEQ_PLAYINGRELEASED: u32 = 0x10;

const NUM_CHANS: usize = 16;
const MAX_NOTES: usize = 32;
const FOR_NEST: usize = 4;
const PERCUSS_CHAN: usize = 9;

const EV_NOTE_OFF: i32 = 0x80;
const EV_NOTE_ON: i32 = 0x90;
const EV_CONTROL: i32 = 0xb0;
const EV_PROGRAM: i32 = 0xc0;
const EV_PITCH: i32 = 0xe0;

const CTR_MODULATION: i32 = 1;
const CTR_DATA_MSB: i32 = 6;
const CTR_PART_VOLUME: i32 = 7;
const CTR_PANPOT: i32 = 10;
const CTR_EXPRESSION: i32 = 11;
const CTR_DATA_LSB: i32 = 38;
const CTR_SUSTAIN: i32 = 64;
const CTR_REVERB: i32 = 91;
const CTR_CHORUS: i32 = 93;
const CTR_RPN_LSB: i32 = 100;
const CTR_RPN_MSB: i32 = 101;
const CTR_PB_RANGE: i32 = 106;
const CTR_CHAN_MUTE: i32 = 107;
const CTR_CALLBACK_PFX: i32 = 108;
const CTR_SEQ_BRANCH: i32 = 109;
const CTR_CHAN_LOCK: i32 = 110;
const CTR_CHAN_PROTECT: i32 = 111;
const CTR_VOICE_PROTECT: i32 = 112;
const CTR_PATCH_BANK_SEL: i32 = 114;
const CTR_INDIRECT_C_PFX: i32 = 115;
const CTR_FOR_LOOP: i32 = 116;
const CTR_NEXT_LOOP: i32 = 117;
const CTR_CLEAR_BEAT_BAR: i32 = 118;
const CTR_CALLBACK_TRIG: i32 = 119;

/// AIL preferences that the sequencer uses.
#[derive(Clone, Copy, Debug)]
pub struct Prefs {
    pub service_rate: i32,
    pub sequences: usize,
    pub default_volume: i32,
    pub quant_advance: i32,
    pub allow_loop_branching: bool,
    pub default_bend_range: i32,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { service_rate: 120, sequences: 8, default_volume: 127, quant_advance: 1, allow_loop_branching: false, default_bend_range: 2 }
    }
}

#[derive(Clone, Copy)]
struct CtrlLog {
    program: [i32; 16],
    pitch_l: [i32; 16],
    pitch_h: [i32; 16],
    c_lock: [i32; 16],
    c_prot: [i32; 16],
    c_mute: [i32; 16],
    c_v_prot: [i32; 16],
    bank: [i32; 16],
    indirect: [i32; 16],
    callback: [i32; 16],
    modu: [i32; 16],
    vol: [i32; 16],
    pan: [i32; 16],
    exp: [i32; 16],
    sus: [i32; 16],
    reverb: [i32; 16],
    chorus: [i32; 16],
    bend_range: [i32; 16],
}

impl CtrlLog {
    fn cleared() -> CtrlLog {
        let n = [-1; 16];
        CtrlLog {
            program: n,
            pitch_l: n,
            pitch_h: n,
            c_lock: n,
            c_prot: n,
            c_mute: n,
            c_v_prot: n,
            bank: n,
            indirect: n,
            callback: n,
            modu: n,
            vol: n,
            pan: n,
            exp: n,
            sus: n,
            reverb: n,
            chorus: n,
            bend_range: n,
        }
    }

    fn write(&mut self, status: i32, d1: i32, d2: i32) {
        let ch = (status & 0x0f) as usize;
        match status & 0xf0 {
            EV_PROGRAM => self.program[ch] = d1,
            EV_PITCH => {
                self.pitch_l[ch] = d1;
                self.pitch_h[ch] = d2;
            }
            EV_CONTROL => match d1 {
                CTR_CHAN_LOCK => self.c_lock[ch] = d2,
                CTR_CHAN_PROTECT => self.c_prot[ch] = d2,
                CTR_CHAN_MUTE => self.c_mute[ch] = d2,
                CTR_VOICE_PROTECT => self.c_v_prot[ch] = d2,
                CTR_PATCH_BANK_SEL => self.bank[ch] = d2,
                CTR_INDIRECT_C_PFX => self.indirect[ch] = d2,
                CTR_CALLBACK_TRIG => self.callback[ch] = d2,
                CTR_MODULATION => self.modu[ch] = d2,
                CTR_PART_VOLUME => self.vol[ch] = d2,
                CTR_PANPOT => self.pan[ch] = d2,
                CTR_EXPRESSION => self.exp[ch] = d2,
                CTR_SUSTAIN => self.sus[ch] = d2,
                CTR_REVERB => self.reverb[ch] = d2,
                CTR_CHORUS => self.chorus[ch] = d2,
                CTR_DATA_MSB => self.bend_range[ch] = d2,
                _ => {}
            },
            _ => {}
        }
    }
}

pub struct Seq {
    pub status: u32,
    /// The XMIDI image (from the sequence's FORM XMID) and chunk offsets in it.
    image: Vec<u8>,
    evnt: usize,
    rbrn: Option<usize>,
    pos: usize,
    chan_map: [usize; 16],
    shadow: CtrlLog,
    for_loop_count: [i32; FOR_NEST],
    for_ptrs: [usize; FOR_NEST],
    note_chan: [i32; MAX_NOTES],
    note_num: [i32; MAX_NOTES],
    note_time: [i32; MAX_NOTES],
    note_count: i32,
    interval_count: i32,
    beat_count: i32,
    measure_count: i32,
    beat_fraction: i32,
    time_fraction: i32,
    time_numerator: i32,
    time_per_beat: i32,
    interval_num: u32,
    pub loop_count: i32,
    pub volume: i32,
    volume_target: i32,
    volume_period: i32,
    volume_accum: i32,
    pub tempo_percent: i32,
    tempo_target: i32,
    tempo_period: i32,
    tempo_accum: i32,
    tempo_error: i32,
    /// The game's trigger callback (a guest address), if any.
    pub trigger_callback: u32,
    pub user_data: [u32; 8],
}

impl Seq {
    fn new() -> Seq {
        Seq {
            status: SEQ_FREE,
            image: Vec::new(),
            evnt: 0,
            rbrn: None,
            pos: 0,
            chan_map: std::array::from_fn(|i| i),
            shadow: CtrlLog::cleared(),
            for_loop_count: [-1; FOR_NEST],
            for_ptrs: [0; FOR_NEST],
            note_chan: [-1; MAX_NOTES],
            note_num: [0; MAX_NOTES],
            note_time: [0; MAX_NOTES],
            note_count: 0,
            interval_count: 0,
            beat_count: 0,
            measure_count: -1,
            beat_fraction: 0,
            time_fraction: 0,
            time_numerator: 4,
            time_per_beat: 500_000 * 16,
            interval_num: 0,
            loop_count: 1,
            volume: 127,
            volume_target: 127,
            volume_period: 0,
            volume_accum: 0,
            tempo_percent: 100,
            tempo_target: 100,
            tempo_period: 0,
            tempo_accum: 0,
            tempo_error: 0,
            trigger_callback: 0,
            user_data: [0; 8],
        }
    }

    fn init_state(&mut self) {
        self.chan_map = std::array::from_fn(|i| i);
        self.shadow = CtrlLog::cleared();
        self.for_loop_count = [-1; FOR_NEST];
        self.note_chan = [-1; MAX_NOTES];
        self.note_count = 0;
        self.interval_count = 0;
        self.beat_count = 0;
        self.measure_count = -1;
        self.beat_fraction = 0;
        self.time_fraction = 0;
        self.time_numerator = 4;
        self.time_per_beat = 500_000 * 16;
        self.interval_num = 0;
    }

    fn rewind(&mut self) {
        self.init_state();
        self.pos = self.evnt + 8;
    }

    fn byte(&self, p: usize) -> u8 {
        self.image.get(p).copied().unwrap_or(0xff)
    }

    fn read_vln(&self, p: &mut usize) -> u32 {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = self.byte(*p);
            *p += 1;
            v = (v << 7) | (b & 0x7f) as u32;
            if b & 0x80 == 0 {
                break;
            }
        }
        v
    }
}

fn message_size(status: i32) -> usize {
    match status & 0xf0 {
        0x80 | 0x90 | 0xa0 | 0xb0 | 0xe0 => 3,
        0xc0 | 0xd0 => 2,
        _ => 0,
    }
}

fn be32(b: &[u8], p: usize) -> usize {
    b.get(p..p + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()) as usize).unwrap_or(0)
}

/// Find sequence `num` of an XMIDI file image (FORM XDIR + CAT XMID, or a bare FORM XMID):
/// returns the FORM XMID block.
pub fn find_sequence(image: &[u8], mut num: i32) -> Option<&[u8]> {
    let mut p = 0usize;
    while p + 12 <= image.len() {
        let tag = &image[p..p + 4];
        let len = 8 + be32(image, p + 4);
        if tag != b"FORM" && tag != b"CAT " {
            return None;
        }
        let kind = &image[p + 8..p + 12];
        if kind == b"XMID" {
            if tag == b"FORM" {
                if num == 0 {
                    return image.get(p..p + len);
                }
                num -= 1;
                p += len;
            } else {
                // CAT XMID: step into it
                p += 12;
            }
            continue;
        }
        p += len;
    }
    None
}

pub struct Driver {
    pub mdi: Mdi,
    pub seqs: Vec<Seq>,
    prefs: Prefs,
    buf: Vec<u8>,
    count: u16,
    lock: [i32; 16],
    locker: [Option<usize>; 16],
    owner: [Option<usize>; 16],
    user: [Option<usize>; 16],
    state: [i32; 16],
    notes: [i32; 16],
    pub master_volume: i32,
    interval_time: i32,
    /// Trigger callbacks (XMIDI controller 119) with no [`Driver::on_trigger`]: (sequence index, channel, value).
    pub triggers: Vec<(usize, i32, i32)>,
    /// The game's trigger callback done here, at the event, as AIL calls it from its timer interrupt in the
    /// middle of the sequence's events: (driver, sequence index, channel, value).
    pub on_trigger: Option<fn(&mut Driver, usize, i32, i32)>,
    pub errors: Vec<String>,
}

impl Driver {
    pub fn new(mdi: Mdi, prefs: Prefs) -> Driver {
        Driver {
            mdi,
            seqs: (0..prefs.sequences.max(1)).map(|_| Seq::new()).collect(),
            prefs,
            buf: Vec::with_capacity(512),
            count: 0,
            lock: [0; 16],
            locker: [None; 16],
            owner: [None; 16],
            user: [None; 16],
            state: [0; 16],
            notes: [0; 16],
            master_volume: 127,
            interval_time: 1_000_000 / prefs.service_rate.max(1),
            triggers: Vec::new(),
            on_trigger: None,
            errors: Vec::new(),
        }
    }

    fn err(&mut self, r: Result<(), String>) {
        if let Err(e) = r
            && self.errors.len() < 32
        {
            self.errors.push(e);
        }
    }

    pub fn flush(&mut self) {
        if self.count == 0 {
            return;
        }
        let buf = std::mem::take(&mut self.buf);
        let r = self.mdi.xmit(&buf, self.count);
        self.buf = buf;
        self.buf.clear();
        self.count = 0;
        self.err(r);
    }

    fn midi(&mut self, status: i32, d1: i32, d2: i32) {
        let size = message_size(status);
        if size == 0 {
            return;
        }
        if self.buf.len() + size > 512 {
            self.flush();
        }
        self.buf.push(status as u8);
        self.buf.push(d1 as u8);
        if size == 3 {
            self.buf.push(d2 as u8);
        }
        self.count += 1;
    }

    fn sysex(&mut self, msg: &[u8]) {
        self.flush();
        let n = msg.len().min(512);
        self.buf.extend_from_slice(&msg[..n]);
        self.count = 1;
        // the driver reads a sysex from the buffer start; xmit sends it as one message
        self.flush();
    }

    pub fn allocate_sequence(&mut self) -> Option<usize> {
        let i = self.seqs.iter().position(|s| s.status == SEQ_FREE)?;
        let s = &mut self.seqs[i];
        s.status = SEQ_DONE;
        s.init_state();
        s.trigger_callback = 0;
        Some(i)
    }

    pub fn release_sequence(&mut self, i: usize) {
        self.stop_sequence(i);
        self.seqs[i].status = SEQ_FREE;
    }

    /// AIL_init_sequence: 1 = ok, 0 = not a sequence, -1 = timbres missing.
    pub fn init_sequence(&mut self, i: usize, file: &[u8], num: i32) -> i32 {
        let Some(form) = find_sequence(file, num) else { return 0 };
        let form = form.to_vec();
        let (mut timb, mut rbrn, mut evnt) = (None, None, None);
        let mut p = 12;
        while p + 8 <= form.len() {
            match &form[p..p + 4] {
                b"TIMB" => timb = Some(p),
                b"RBRN" => rbrn = Some(p),
                b"EVNT" => evnt = Some(p),
                _ => {}
            }
            let n = be32(&form, p + 4);
            p += 8 + n + (n & 1);
        }
        let Some(evnt) = evnt else { return 0 };
        let default_volume = self.prefs.default_volume;
        let s = &mut self.seqs[i];
        s.status = SEQ_DONE;
        s.image = form;
        s.evnt = evnt;
        s.rbrn = rbrn;
        s.trigger_callback = 0;
        s.loop_count = 1;
        s.rewind();
        s.volume = default_volume;
        s.volume_target = default_volume;
        s.volume_period = 0;
        s.volume_accum = 0;
        s.tempo_percent = 100;
        s.tempo_target = 100;
        s.tempo_period = 0;
        s.tempo_accum = 0;
        s.tempo_error = 0;
        let Some(t) = timb else { return 1 };
        let len = (8 + be32(&s.image, t + 4)).min(512);
        let chunk = s.image[t..(t + len).min(s.image.len())].to_vec();
        if chunk.len() < 10 || u16::from_le_bytes([chunk[8], chunk[9]]) == 0 {
            return 1;
        }
        self.flush();
        match self.mdi.install_timbres(&chunk) {
            Ok(true) => 1,
            Ok(false) => -1,
            Err(e) => {
                self.errors.push(e);
                -1
            }
        }
    }

    pub fn start_sequence(&mut self, i: usize) {
        if self.seqs[i].status == SEQ_FREE {
            return;
        }
        self.stop_sequence(i);
        self.seqs[i].rewind();
        self.seqs[i].status = SEQ_PLAYING;
    }

    pub fn stop_sequence(&mut self, i: usize) {
        let st = self.seqs[i].status;
        if st != SEQ_PLAYING && st != SEQ_PLAYINGRELEASED {
            return;
        }
        self.seqs[i].status = SEQ_STOPPED;
        self.flush_note_queue(i);
        for log in 0..NUM_CHANS {
            let s = &self.seqs[i];
            let phys = s.chan_map[log];
            let (sus, prot, vprot, lock) = (s.shadow.sus[log], s.shadow.c_prot[log], s.shadow.c_v_prot[log], s.shadow.c_lock[log]);
            if sus >= 64 {
                self.midi(EV_CONTROL | phys as i32, CTR_SUSTAIN, 0);
            }
            if prot >= 64 {
                self.lock[phys] = 0;
            }
            if vprot >= 64 {
                self.midi(EV_CONTROL | phys as i32, CTR_VOICE_PROTECT, 0);
            }
            if lock >= 64 {
                self.release_channel(phys as i32 + 1);
            }
        }
    }

    pub fn resume_sequence(&mut self, i: usize) {
        match self.seqs[i].status {
            SEQ_STOPPED => {
                for log in 0..NUM_CHANS {
                    if self.seqs[i].shadow.c_lock[log] >= 64 {
                        let ch = self.lock_channel() - 1;
                        self.seqs[i].chan_map[log] = if ch == -1 { log } else { ch as usize };
                    }
                }
                for log in 0..NUM_CHANS {
                    self.refresh_channel(i, log);
                }
                self.seqs[i].status = SEQ_PLAYING;
            }
            SEQ_DONE => self.seqs[i].status = SEQ_PLAYING,
            _ => {}
        }
    }

    pub fn end_sequence(&mut self, i: usize) {
        let st = self.seqs[i].status;
        if st == SEQ_FREE || st == SEQ_DONE {
            return;
        }
        self.stop_sequence(i);
        self.seqs[i].status = SEQ_DONE;
    }

    pub fn set_sequence_tempo(&mut self, i: usize, tempo: i32, ms: i32) {
        let s = &mut self.seqs[i];
        s.tempo_target = tempo;
        if s.tempo_percent == s.tempo_target {
            return;
        }
        if ms == 0 {
            s.tempo_percent = s.tempo_target;
        } else {
            s.tempo_period = (ms * 1000) / (s.tempo_percent - s.tempo_target).abs();
            s.tempo_accum = 0;
        }
    }

    pub fn set_sequence_volume(&mut self, i: usize, volume: i32, ms: i32) {
        let s = &mut self.seqs[i];
        s.volume_target = volume;
        if s.volume == s.volume_target {
            return;
        }
        if ms == 0 {
            s.volume = s.volume_target;
        } else {
            s.volume_period = (ms * 1000) / (s.volume - s.volume_target).abs();
            s.volume_accum = 0;
        }
        self.update_volume(i);
    }

    pub fn set_master_volume(&mut self, v: i32) {
        if self.master_volume == v {
            return;
        }
        self.master_volume = v;
        for i in 0..self.seqs.len() {
            let st = self.seqs[i].status;
            if st == SEQ_PLAYING || st == SEQ_PLAYINGRELEASED {
                self.update_volume(i);
            }
        }
    }

    pub fn branch_index(&mut self, i: usize, marker: u32) {
        let s = &mut self.seqs[i];
        let Some(r) = s.rbrn else { return };
        let n = u16::from_le_bytes([s.byte(r + 8), s.byte(r + 9)]) as usize;
        for k in 0..n {
            let e = r + 10 + 6 * k;
            let bnum = u16::from_le_bytes([s.byte(e), s.byte(e + 1)]) as u32;
            if bnum == marker {
                let off = u32::from_le_bytes([s.byte(e + 2), s.byte(e + 3), s.byte(e + 4), s.byte(e + 5)]) as usize;
                s.pos = s.evnt + 8 + off;
                s.interval_count = 0;
                if !self.prefs.allow_loop_branching {
                    s.for_loop_count = [-1; FOR_NEST];
                }
                return;
            }
        }
    }

    pub fn lock_channel(&mut self) -> i32 {
        let mut ch: i32 = -1;
        let mut best = i32::MAX;
        for pass in 0..2 {
            for i in (0..NUM_CHANS).rev() {
                if i == PERCUSS_CHAN || self.lock[i] == 1 || (pass == 0 && self.lock[i] == 2) {
                    continue;
                }
                if self.notes[i] < best {
                    best = self.notes[i];
                    ch = i as i32;
                }
            }
            if ch != -1 {
                break;
            }
        }
        if ch == -1 {
            return 0;
        }
        let c = ch as usize;
        self.midi(EV_CONTROL | ch, CTR_SUSTAIN, 0);
        self.notes_off_on_phys(c);
        self.state[c] = self.lock[c];
        self.lock[c] = 1;
        self.locker[c] = None;
        self.owner[c] = self.user[c];
        ch + 1
    }

    fn notes_off_on_phys(&mut self, c: usize) {
        for s in 0..self.seqs.len() {
            if self.seqs[s].status == SEQ_FREE {
                continue;
            }
            for j in 0..MAX_NOTES {
                let nc = self.seqs[s].note_chan[j];
                if nc == -1 || self.seqs[s].chan_map[nc as usize] != c {
                    continue;
                }
                let num = self.seqs[s].note_num[j];
                self.send(s, nc | EV_NOTE_OFF, num, 0, false);
                self.seqs[s].note_chan[j] = -1;
            }
        }
    }

    pub fn release_channel(&mut self, channel: i32) {
        let c = (channel - 1) as usize;
        if c >= NUM_CHANS || self.lock[c] != 1 {
            return;
        }
        self.lock[c] = self.state[c];
        self.user[c] = self.owner[c];
        self.midi(EV_CONTROL | c as i32, CTR_SUSTAIN, 0);
        self.notes_off_on_phys(c);
        if let Some(o) = self.owner[c]
            && self.seqs[o].status != SEQ_FREE
        {
            self.refresh_channel(o, c);
        }
    }

    pub fn map_sequence_channel(&mut self, i: usize, seq_channel: i32, new_channel: i32) {
        let (log, phys) = ((seq_channel - 1) as usize & 15, (new_channel - 1) as usize & 15);
        self.seqs[i].chan_map[log] = phys;
        if self.lock[phys] == 1 && self.locker[phys] != Some(i) {
            self.locker[phys] = Some(i);
        }
    }

    /// AIL_send_channel_voice_message from the application (`seq` None = physical channel).
    pub fn send_channel_voice_message(&mut self, seq: Option<usize>, status: i32, d1: i32, d2: i32) {
        match seq {
            None => {
                let mut d2 = d2;
                if status & 0xf0 == EV_CONTROL && d1 == CTR_PART_VOLUME {
                    d2 = (d2 * self.master_volume / 127).clamp(0, 127);
                }
                self.midi(status, d1, d2);
            }
            Some(i) => self.send(i, status, d1, d2, false),
        }
    }

    fn send(&mut self, i: usize, status: i32, d1: i32, d2: i32, ica_enable: bool) {
        let st = status & 0xf0;
        let log = (status & 0x0f) as usize;
        let phys = self.seqs[i].chan_map[log];
        let mut d2 = d2;
        if st == EV_CONTROL && ica_enable && self.seqs[i].shadow.indirect[log] != -1 {
            d2 = self.seqs[i].shadow.indirect[log];
            self.seqs[i].shadow.indirect[log] = -1;
        }
        if st == EV_CONTROL || st == EV_PROGRAM || st == EV_PITCH {
            self.seqs[i].shadow.write(st | log as i32, d1, d2);
        }
        if st == EV_CONTROL {
            match d1 {
                CTR_INDIRECT_C_PFX | CTR_CALLBACK_PFX => {
                    // no ICA array or prefix callback registered by the game
                }
                CTR_PB_RANGE => {
                    self.send(i, EV_CONTROL | log as i32, CTR_RPN_LSB, 0, false);
                    self.send(i, EV_CONTROL | log as i32, CTR_RPN_MSB, 0, false);
                    self.send(i, EV_CONTROL | log as i32, CTR_DATA_LSB, 0, false);
                }
                CTR_PART_VOLUME => {
                    d2 = (d2 * self.seqs[i].volume * self.master_volume / (127 * 127)).clamp(0, 127);
                }
                CTR_CLEAR_BEAT_BAR => {
                    let s = &mut self.seqs[i];
                    s.beat_count = 0;
                    s.measure_count = 0;
                    s.beat_fraction = -s.time_fraction;
                    return;
                }
                CTR_CALLBACK_TRIG => {
                    if self.seqs[i].trigger_callback != 0 {
                        match self.on_trigger {
                            Some(h) => h(self, i, log as i32, d2),
                            None => self.triggers.push((i, log as i32, d2)),
                        }
                    }
                    return;
                }
                CTR_FOR_LOOP => {
                    let s = &mut self.seqs[i];
                    if let Some(k) = s.for_loop_count.iter().position(|&c| c == -1) {
                        s.for_loop_count[k] = d2;
                        // the loop body starts after this 3-byte event
                        s.for_ptrs[k] = s.pos + 3;
                    }
                    return;
                }
                CTR_NEXT_LOOP => {
                    if d2 < 64 {
                        return;
                    }
                    let s = &mut self.seqs[i];
                    if let Some(k) = s.for_loop_count.iter().rposition(|&c| c != -1) {
                        if s.for_loop_count[k] == 0 {
                            s.pos = s.for_ptrs[k];
                        } else {
                            s.for_loop_count[k] -= 1;
                            if s.for_loop_count[k] == 0 {
                                s.for_loop_count[k] = -1;
                            } else {
                                s.pos = s.for_ptrs[k];
                            }
                        }
                    }
                    return;
                }
                CTR_SEQ_BRANCH => {
                    self.branch_index(i, d2 as u32);
                    return;
                }
                CTR_CHAN_PROTECT => {
                    if self.lock[phys] != 1 {
                        self.lock[phys] = if d2 < 64 { 0 } else { 2 };
                    }
                    return;
                }
                CTR_CHAN_LOCK => {
                    if d2 >= 64 {
                        let c = self.lock_channel();
                        if c == 0 {
                            return;
                        }
                        self.map_sequence_channel(i, log as i32 + 1, c);
                        self.locker[(c - 1) as usize] = Some(i);
                    } else {
                        if self.lock[phys] != 1 {
                            return;
                        }
                        self.flush_channel_notes(i, log as i32);
                        self.release_channel(phys as i32 + 1);
                        self.map_sequence_channel(i, log as i32 + 1, log as i32 + 1);
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.lock[phys] == 1 && self.locker[phys] != Some(i) {
            return;
        }
        if st == EV_NOTE_ON {
            self.notes[phys] += 1;
        } else if st == EV_NOTE_OFF {
            self.notes[phys] -= 1;
        }
        self.user[phys] = Some(i);
        if st == EV_NOTE_ON && self.seqs[i].shadow.c_mute[log] >= 64 {
            return;
        }
        self.midi(st | phys as i32, d1, d2);
    }

    fn flush_channel_notes(&mut self, i: usize, channel: i32) {
        for k in 0..MAX_NOTES {
            if self.seqs[i].note_chan[k] != channel {
                continue;
            }
            let num = self.seqs[i].note_num[k];
            self.send(i, channel | EV_NOTE_OFF, num, 0, false);
            self.seqs[i].note_chan[k] = -1;
        }
    }

    fn flush_note_queue(&mut self, i: usize) {
        for k in 0..MAX_NOTES {
            let ch = self.seqs[i].note_chan[k];
            if ch == -1 {
                continue;
            }
            let num = self.seqs[i].note_num[k];
            self.send(i, ch | EV_NOTE_OFF, num, 0, false);
            self.seqs[i].note_chan[k] = -1;
        }
        self.seqs[i].note_count = 0;
    }

    fn refresh_channel(&mut self, i: usize, ch: usize) {
        let sh = self.seqs[i].shadow;
        let c = ch as i32;
        if sh.bank[ch] != -1 {
            self.send(i, EV_CONTROL | c, CTR_PATCH_BANK_SEL, sh.bank[ch], false);
        }
        if sh.program[ch] != -1 {
            self.send(i, EV_PROGRAM | c, sh.program[ch], 0, false);
        }
        if sh.pitch_h[ch] != -1 {
            self.send(i, EV_PITCH | c, sh.pitch_l[ch], sh.pitch_h[ch], false);
        }
        for (ctl, v) in [
            (CTR_CHAN_MUTE, sh.c_mute[ch]),
            (CTR_CHAN_PROTECT, sh.c_prot[ch]),
            (CTR_VOICE_PROTECT, sh.c_v_prot[ch]),
            (CTR_MODULATION, sh.modu[ch]),
            (CTR_PART_VOLUME, sh.vol[ch]),
            (CTR_PANPOT, sh.pan[ch]),
            (CTR_EXPRESSION, sh.exp[ch]),
            (CTR_SUSTAIN, sh.sus[ch]),
            (CTR_REVERB, sh.reverb[ch]),
            (CTR_CHORUS, sh.chorus[ch]),
            (CTR_PB_RANGE, sh.bend_range[ch]),
        ] {
            if v != -1 {
                self.send(i, EV_CONTROL | c, ctl, v, false);
            }
        }
    }

    fn update_volume(&mut self, i: usize) {
        for ch in 0..NUM_CHANS {
            let v = self.seqs[i].shadow.vol[ch];
            if v != -1 {
                self.send(i, EV_CONTROL | ch as i32, CTR_PART_VOLUME, v, false);
            }
        }
    }

    /// One interval of one sequence (XMI_playback_update): 0 = playing, 1 = done, 2 = stop serving.
    fn playback_update(&mut self, i: usize) -> i32 {
        let mut done = 0;
        self.seqs[i].tempo_error += self.seqs[i].tempo_percent;
        while self.seqs[i].tempo_error >= 100 {
            self.seqs[i].tempo_error -= 100;
            if self.seqs[i].note_count > 0 {
                for k in 0..MAX_NOTES {
                    let ch = self.seqs[i].note_chan[k];
                    if ch == -1 {
                        continue;
                    }
                    self.seqs[i].note_time[k] -= 1;
                    if self.seqs[i].note_time[k] > 0 {
                        continue;
                    }
                    let num = self.seqs[i].note_num[k];
                    self.send(i, ch | EV_NOTE_OFF, num, 0, false);
                    self.seqs[i].note_chan[k] = -1;
                    self.seqs[i].note_count -= 1;
                    if self.seqs[i].note_count == 0 {
                        break;
                    }
                }
            }
            self.seqs[i].interval_count -= 1;
            if self.seqs[i].interval_count <= 0 {
                loop {
                    if done != 0 {
                        break;
                    }
                    let p = self.seqs[i].pos;
                    let status = self.seqs[i].byte(p);
                    if status < 0x80 {
                        break;
                    }
                    match status {
                        0xff => {
                            let typ = self.seqs[i].byte(p + 1);
                            let mut q = p + 2;
                            let len = self.seqs[i].read_vln(&mut q) as usize;
                            self.seqs[i].pos = q;
                            match typ {
                                0x2f => {
                                    done = 1;
                                    let s = &mut self.seqs[i];
                                    let again = s.loop_count == 0 || {
                                        s.loop_count -= 1;
                                        s.loop_count != 0
                                    };
                                    if again {
                                        s.pos = s.evnt + 8;
                                        s.beat_count = 0;
                                        s.measure_count = -1;
                                        s.beat_fraction = 0;
                                        // as AIL: the pointer is rewound, the meta length still skipped
                                    } else {
                                        s.loop_count = 1;
                                        self.stop_sequence(i);
                                        self.seqs[i].status = SEQ_DONE;
                                    }
                                }
                                0x51 => {
                                    let s = &mut self.seqs[i];
                                    let t = ((s.byte(q) as i32) << 16) | ((s.byte(q + 1) as i32) << 8) | s.byte(q + 2) as i32;
                                    s.time_per_beat = t * 16;
                                }
                                0x58 => {
                                    let rate = self.prefs.service_rate.max(1);
                                    let s = &mut self.seqs[i];
                                    s.time_numerator = s.byte(q) as i32;
                                    let t = s.byte(q + 1) as i32 - 2;
                                    let qn = 16_000_000 / rate;
                                    s.time_fraction = if t < 0 { qn >> (-t) } else { qn << t };
                                    s.beat_fraction = -s.time_fraction;
                                    s.beat_count = 0;
                                    s.measure_count += 1;
                                }
                                _ => {}
                            }
                            self.seqs[i].pos += len;
                        }
                        0xf0 | 0xf7 => {
                            let mut q = p + 1;
                            let len = self.seqs[i].read_vln(&mut q) as usize;
                            let total = len + (q - p);
                            let msg: Vec<u8> = (0..total).map(|k| self.seqs[i].byte(p + k)).collect();
                            self.sysex(&msg);
                            self.seqs[i].pos = p + total;
                        }
                        _ => {
                            let channel = (status & 0x0f) as i32;
                            let st = (status & 0xf0) as i32;
                            let (d1, d2) = (self.seqs[i].byte(p + 1) as i32, self.seqs[i].byte(p + 2) as i32);
                            self.send(i, status as i32, d1, d2, true);
                            if self.seqs[i].status != SEQ_PLAYING && self.seqs[i].status != SEQ_PLAYINGRELEASED {
                                // stopped from within (end of a NEXT-less loop, a callback is queued only)
                            }
                            if st != EV_NOTE_ON {
                                if self.seqs[i].pos == p {
                                    self.seqs[i].pos = p + message_size(status as i32).max(1);
                                }
                            } else {
                                let Some(k) = self.seqs[i].note_chan.iter().position(|&c| c == -1) else {
                                    self.errors.push("internal note queue overflow".into());
                                    self.stop_sequence(i);
                                    self.seqs[i].status = SEQ_DONE;
                                    return 2;
                                };
                                let s = &mut self.seqs[i];
                                s.note_count += 1;
                                s.note_chan[k] = channel;
                                s.note_num[k] = d1;
                                let mut q = p + 3;
                                s.note_time[k] = s.read_vln(&mut q) as i32;
                                s.pos = q;
                            }
                        }
                    }
                }
                if done == 0 {
                    let s = &mut self.seqs[i];
                    s.interval_count = s.byte(s.pos) as i32;
                    s.pos += 1;
                }
            }
            if done == 0 {
                let s = &mut self.seqs[i];
                s.beat_fraction += s.time_fraction;
                if s.beat_fraction >= s.time_per_beat {
                    s.beat_fraction -= s.time_per_beat;
                    s.beat_count += 1;
                    if s.beat_count >= s.time_numerator {
                        s.beat_count = 0;
                        s.measure_count += 1;
                    }
                }
            }
        }
        done
    }

    /// One tick of the XMIDI timer service (XMI_serve).
    pub fn serve(&mut self) {
        for i in 0..self.seqs.len() {
            if self.seqs[i].status != SEQ_PLAYING {
                continue;
            }
            self.seqs[i].interval_num = self.seqs[i].interval_num.wrapping_add(1);
            let done = self.playback_update(i);
            if done == 2 {
                break;
            }
            if done == 0 {
                let it = self.interval_time;
                let s = &mut self.seqs[i];
                if s.volume != s.volume_target {
                    s.volume_accum += it;
                    while s.volume_period > 0 && s.volume_accum >= s.volume_period {
                        s.volume_accum -= s.volume_period;
                        if s.volume_target > s.volume {
                            s.volume += 1;
                        } else {
                            s.volume -= 1;
                        }
                        if s.volume == s.volume_target {
                            break;
                        }
                    }
                    if s.interval_num & 7 == 0 {
                        self.update_volume(i);
                    }
                }
                let s = &mut self.seqs[i];
                if s.tempo_percent != s.tempo_target {
                    s.tempo_accum += it;
                    while s.tempo_period > 0 && s.tempo_accum >= s.tempo_period {
                        s.tempo_accum -= s.tempo_period;
                        if s.tempo_target > s.tempo_percent {
                            s.tempo_percent += 1;
                        } else {
                            s.tempo_percent -= 1;
                        }
                        if s.tempo_percent == s.tempo_target {
                            break;
                        }
                    }
                }
            }
        }
        self.flush();
    }
}
