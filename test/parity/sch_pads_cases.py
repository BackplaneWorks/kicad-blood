#!/usr/bin/env python3
"""Makes PADS Logic schematics (ASCII) of all kinds: sch_pads_cases.py FOLDER [N] [SEED]

Compare them with `sch_import_diff.py BIN FOLDER`. Each has parts with gates, connectors placed pin by pin, hidden power
pins, power symbols by name and by variant, arcs, texts, both forms of decals and parts, and one to five sheets.
"""
import random
import sys
from pathlib import Path

PINS = ['PIN', 'PINB', 'PCLK', 'PCLKB', 'PINSHORT', 'PINLONG', 'PINVRTS', 'PINORB', '']
SIZES = ['A', 'B', 'C', 'D', 'E', 'A0', 'A1', 'A2', 'A3', 'A4', 'a4', 'USLetter', 'Q', '']
NETS = ['GND', 'AGND', '+5V', '-12V', '+13V', 'VCC', 'V+', '/RESET', '/CS', 'DATA', 'CLK', '$$$12', 'N[0..3]', 'EARTH', 'a/b']
VARIANTS = [('GND', 'G'), ('CHGND', 'G'), ('+5V', 'P'), ('+RAIL', 'P'), ('RAILS', 'P'), ('+ARROW', 'P'), ('ARROW', 'P'), ('+BUBBLE', 'P'), ('BUBBLE', 'P'), ('IN', 'P')]
FONT = '"Default Font"'


class Made:
    def __init__(self, r):
        self.r, self.out = r, []
        self.types, self.decals, self.wires, self.ports = [], [], [], 0

    def say(self, *rows):
        self.out.extend(rows)

    def at(self):
        return f'{self.r.randrange(2, 80) * 100} {self.r.randrange(2, 70) * 100}'

    def just(self):
        return self.r.choice([0, 1, 2, 3, 4, 6, 8, 9, 12, 5, 13])

    def text(self, y=0):
        r = self.r
        self.say(f'{self.at()} {r.choice([0, 0, 1, 90, 180])} {self.just()} {r.choice([100, 150, 97, 0])} {r.choice([0, 10, 7])} 0 {FONT}', r.choice(['NOTE', 'two words', 'x "y"', 'Größe', '']) or ' ')

    def shape(self):
        r = self.r
        kind = r.choice(['OPEN', 'OPEN', 'CLOSED', 'CIRCLE', 'COPCLS', 'ARC', 'TILTED'])
        w, s = r.choice([0, 5, 10, 13]), r.choice([255, 255, 0, 1, -2, -3, -4, -5, 254])
        n = lambda: r.randrange(-30, 31) * 10
        if kind == 'CIRCLE':
            x, y = n(), n()
            return [f'CIRCLE 2 {w} {s}', f'{x} {y}', f'{x + r.randrange(1, 20) * 10 + r.choice([0, 5])} {y}']
        if kind in ('CLOSED', 'COPCLS'):
            x, y, a, b = n(), n(), r.randrange(1, 20) * 10, r.randrange(1, 20) * 10
            return [f'{kind} 5 {w} {s}', f'{x} {y}', f'{x + a} {y}', f'{x + a} {y + b}', f'{x} {y + b}', f'{x} {y}']
        if kind == 'TILTED':
            return [f'{r.choice(["CLOSED", "COPCLS"])} 4 {w} {s}', '0 0', f'{r.randrange(1, 20) * 10} 0', f'50 {r.randrange(1, 20) * 10}', '0 0']
        if kind == 'ARC':
            rad = r.randrange(2, 20) * 10
            x, y, turn = n(), n(), r.choice([900, 1800, -900, -1800, 2700])
            end = {900: (x, y + rad), 1800: (x - rad, y), -900: (x, y - rad), -1800: (x - rad, y), 2700: (x, y - rad)}[turn]
            return [f'OPEN 3 {w} {s}', f'{x + rad} {y} 0 {turn} {x - rad} {y - rad} {x + rad} {y + rad}', f'{end[0]} {end[1]}', f'{end[0] - 50} {end[1]}']
        c = r.randrange(2, 6)
        return [f'OPEN {c} {w} {s}'] + [f'{n()} {n()}' + r.choice(['', '    ']) for _ in range(c)]

    def decal(self, name, pins):
        r = self.r
        shapes = [self.shape() for _ in range(r.randrange(0, 4))]
        self.decals.append((name, pins))
        self.say(f'{name}   32000 32000 100 10 100 10 2 {len(shapes)} 0 {pins} 0 0', 'TIMESTAMP 2020.06.02.20.45.08', FONT, r.choice([FONT, 'Regular Arial']),
                 f'0 130 0 4 100 10 {FONT}', 'REF-DES', f'0 100 0 6 100 10 {FONT}', 'PART-TYPE')
        for s in shapes:
            self.say(*s)
        if r.random() < .3:
            self.say(f'{r.randrange(-9, 9) * 10} 40 {r.choice([0, 90])} 0 100 10 {FONT}', 'INNER')
        for k in range(pins):
            self.say(f'T{(-300 if k % 2 else 300)} {k * 100 - 200} {r.choice([0, 90, 180, 270])} {r.randrange(4)} 140 20 0 1 230 0 0 8 {r.choice(PINS)}', 'P0 0 0 0 0 0 0 0 192')
        self.say('')

    def make(self):
        r, say = self.r, self.say
        say('*PADS-' + r.choice(['LOGIC-V9.0', 'POWERLOGIC-V5.2', 'LOGIC-V9.5-CP1250']) + '* DESIGN EXPORT', '*SCH*', 'UNITS ' + r.choice('012'))
        size = r.choice(SIZES)
        if size:
            say(f'SHEET SIZE   {size}')
        if r.random() < .6:
            say(f'LINEWIDTH {r.choice([0, 1, 10, 7])}')
        if r.random() < .5:
            say('JOBNAME      ' + r.choice(['"My job"', 'job.sch']))
        if r.random() < .5:
            say('BORDER NAME FRAME')
        if r.random() < .5:
            say('*FIELDS*')
            for f in r.sample(['Title', 'TITLE1', 'DATE', 'Drawn Date', 'Revision', 'VER', 'Company Name', 'DN', 'DESIGNER', 'DRAWNBY', 'BUILTFOR'], 5):
                say(f'"{f}" {r.choice(["", "value of " + f, "7"])}')
        sheets = r.choice([0, 1, 1, 2, 3, 5])
        for number in range(1, sheets + 1) if sheets else [0]:
            if number:
                say(f'*SHT* {number} {r.choice(["Main", "Page" + str(number)])} 0 Root', '*CAE*')
            self.sheet(number)
        say('*END*')
        return '\r\n'.join(self.out) + '\r\n'

    def sheet(self, number):
        r, say = self.r, self.say
        say('', '*TEXT* FREE TEXT', '')
        for _ in range(r.randrange(0, 4)):
            self.text()
        say('', '*LINES* LINES ITEMS', '')
        for i in range(r.randrange(0, 4)):
            say(f'{r.choice(["FRAME", "DRW" + str(i)])} LINES {self.at()} 10 17')
            for _ in range(r.randrange(1, 4)):
                say(*self.shape())
            if r.random() < .4:
                self.text()
            say('')
        say('*CAEDECAL* ITEMS', '')
        if number < 2:
            say('PIN 34000 34000 100 10 100 10 0 1 0 0 0 1', 'TIMESTAMP 1970.01.01.00.00.00', FONT, FONT, 'OPEN 2 10 255', '0 0', f'{r.choice([200, 100, 140])} 0', '')
        for i in range(r.randrange(2, 5)):
            self.decal(f'DEC{number}{i}', r.randrange(1, 5))
        say('*PARTTYPE* ITEMS', '')
        for i in range(r.randrange(2, 7)):
            self.type(f'T{number}{i}')
        if number < 2:
            for name, kinds in (('$GND_SYMS', 'G'), ('$PWR_SYMS', 'P')):
                some = r.sample([v for v in VARIANTS if v[1] == kinds], 2)
                say(f'{name} UND 2 0 2 0 0')
                if r.random() < .5:
                    say(f'{name[1:4]} 2', *[f'{v} {k}' for v, k in some])
                else:
                    for v, k in some:
                        say(f'G:{v} 0 1', f'1.0.{k}')
                say('')
            say('$OSR_SYMS UND 1 0 2 0 0', 'OFF 1', 'REFOUT U', '')
        say('*PART* ITEMS', '')
        names = set()
        for i in range(r.randrange(1, 10)):
            self.part(number * 100 + i, names)
        say('*BUSSES*', '', '*OFFPAGE REFS*', '')
        marks = []
        for _ in range(r.randrange(0, 7)):
            self.ports += 1
            net, x, y = r.choice(NETS), r.randrange(2, 80) * 100, r.randrange(2, 70) * 100
            kind = r.choice(['$OSR_SYMS', '$OSR_SYMS', '$GND_SYMS', '$PWR_SYMS', 'NONE'])
            say(f'@@@O{self.ports} {net} {kind} {x} {y} {r.choice([0, 90])} 0 {r.choice([0, 1, 3, -1])}')
            marks.append((self.ports, net, x, y))
        say('', '*TIEDOTS*', '')
        lines = []
        for k, net, x, y in marks:
            dx, dy = r.choice([(300, 0), (-300, 0), (0, 300), (0, -300)])
            corners = [(x, y), (x + dx, y + dy)] + ([(x + dx + 200, y + dy)] if r.random() < .5 else [])
            ends = [f'@@@O{k}', r.choice(['@@@D7', 'U1.3'] + [f'{b}.{p}' for b, p in self.plugs[-3:]])]
            if r.random() < .4:
                ends.reverse()
                corners.reverse()
            lines.append(f'*SIGNAL* {net} 0 0\r\n{ends[0]} {ends[1]} {len(corners)} 0\r\n' + '\r\n'.join(f'{a} {b}' for a, b in corners))
        say('*CONNECTION*', '', *lines, '')
        say('*NETNAMES*', '')
        for k, net, x, y in marks:
            if r.random() < .3:
                say(f'{net} @@@O{k} {r.choice([-60, 0, 60])} {r.choice([-90, 10, 60])} 0 0 0 0 0 0 0 100 10 {FONT}')

    plugs: list = []

    def type(self, name):
        r, say = self.r, self.say
        kind = r.choice(['gate', 'gate', 'gates', 'conn', 'v5', 'v5s', 'none'])
        category = r.choice(['CAP', 'RES', 'IND', 'TTL', 'UND', 'DIO'])
        if kind in ('conn',):
            category = 'CON'
        some = lambda: r.choice(self.decals)
        hidden = r.random() < .3
        say(f'{name} {category} 1 0 0 0', 'TIMESTAMP 2020.06.02.20.45.08')
        gates = 1
        if kind in ('gate', 'gates'):
            gates = 1 if kind == 'gate' else r.randrange(2, 4)
            for g in range(gates):
                decal, pins = some()
                many = r.choice([1, 1, 2])
                say(f'GATE {many} {pins} 0', decal, *([some()[0]] if many == 2 else []))
                named = r.random() < .5
                diode = pins == 2 and r.random() < .5
                for k in range(pins):
                    number = 'AK'[k] if diode else str(g * 10 + k + 1)
                    say(f'{number} 0 {r.choice("LSBPGUZ")}' + (f' N{k}' if named and not diode else ''))
        elif kind == 'conn':
            decal = some()[0]
            say(f'CONN 1 {4}', f'{decal} L', *[f'{k} 0 {r.choice("LSU")}' for k in range(1, 5)])
        elif kind in ('v5', 'v5s'):
            gates = 1 if kind == 'v5' else 2
            for g in range(gates):
                decal, pins = some()
                say(f'G:{decal}:{some()[0]} 0 {pins}', ' '.join(f'{g * 10 + k + 1}.0.{r.choice("LSU")}' + r.choice(['', f'.P{k}']) for k in range(pins)))
        if hidden:
            say('SIGPIN 14 GND', r.choice(['SIGPIN 1.50.VCC', 'SIGPIN 7 VCC', 'SIGPIN 8.20']))
        say('')
        self.types.append((name, kind, gates))

    def part(self, index, names):
        r, say = self.r, self.say
        roll = r.random()
        turn, mirror = r.randrange(4), r.choice([0, 0, 0, 1, 2, 3])
        if roll < .15:
            net = r.choice(['GND', '+5V', '-9V', 'VDD', '/X', 'NET'])
            say(f'PW{index} {net} {r.choice(["$GND_SYMS", "$PWR_SYMS"])} {self.at()} {turn} {mirror} {r.choice([0, 1, 4])}', '')
            return
        name, kind, gates = r.choice(self.types)
        refs = [(f'U{index}', 0)]
        if kind == 'conn':
            refs = [(f'J{index}{r.choice("-.")}{k}', 0) for k in r.sample([1, 2, 3, 4], r.randrange(1, 4))]
            sep = refs[0][0][len(f'J{index}')]
            refs = [(f'J{index}{sep}{a.split(sep)[1] if sep in a else a[-1]}', 0) for a, _ in refs]
            self.plugs = self.plugs + [(f'J{index}', a[-1]) for a, _ in refs]
        elif gates > 1:
            refs = [(f'U{index}-{"ABC"[g]}', g) for g in range(gates)]
        elif r.random() < .2:
            refs = [(f'U{index}', 1)]
        if r.random() < .05:
            name = 'MISSING'
        for ref, gate in refs:
            if ref in names:
                continue
            names.add(ref)
            if r.random() < .15:
                say(f'{ref} {name} {self.at()} {turn * 90} {r.choice("NMY")}', f'@VALUE "10 k" 20 30 0 50 Y', '@Tolerance 5% 0 40 90 60 N', '')
                continue
            notes = r.sample(['REF-DES', 'PART-TYPE', 'VALUE', 'Value1', 'Ref.Des.', 'PCB DECAL', '*', 'Tolerance', 'Description', 'mfr'], r.randrange(0, 5))
            given = r.sample([('VALUE', '10k'), ('VALUE1', '22n'), ('Tolerance', '5%'), ('PCB DECAL', 'R0805'), ('Description', 'a part'), ('mfr', 'ACME'), ('PN', '12-3'), ('Empty', ''), ('Datasheet', 'http://x')], r.randrange(0, 6))
            say(f'{ref} {name} {self.at()} {turn} {mirror} 100 10 100 10 {len(notes)} {len(given)} 2 0 {gate} 0')
            if notes or given:
                say(FONT, FONT)
            for n in notes:
                say(f'{r.randrange(-30, 30) * 10} {r.randrange(-30, 30) * 10} {r.choice([0, 0, 90])} {self.just()} {r.choice([100, 97, 0])} {r.choice([0, 10])} {r.choice([0, 8])} {FONT}', n)
            say(*[f'"{a}" {b}' for a, b in given])
            if notes or given:
                say('0 34 16 0 0')
            say('')


if __name__ == '__main__':
    to = Path(sys.argv[1])
    to.mkdir(parents=True, exist_ok=True)
    count, seed = int(sys.argv[2]) if len(sys.argv) > 2 else 40, int(sys.argv[3]) if len(sys.argv) > 3 else 1
    for i in range(count):
        (to / f'pads{seed}_{i}.txt').write_bytes(Made(random.Random(seed * 10007 + i)).make().encode())
