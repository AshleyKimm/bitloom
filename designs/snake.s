# Snake for the Bitloom console. It plays itself until a button is pressed.
#
#   s0 head square    s1 direction         s2 ring index of the head
#   s4 food square    s3 ring index of the tail
#   s5 score          s6 time of last move s7 1 while playing itself
#   s8 random state   s9 I/O base          s10 picture base
#   s11 next direction (0 up, 1 left, 2 down, 3 right)
        .equ TAKEN, 0x0c00      # one byte per square: wall or snake
        .equ RING,  0x1000      # squares of the snake, 1024 words
        .equ GROUND, 0b000001
        .equ WALL,   0b010110
        .equ BODY,   0b001100
        .equ HEAD,   0b101110
        .equ FOOD,   0b110100
        .equ DEAD,   0b110001
        .equ TEXT,   0b111111

        li   s9, 0x10000000
        li   s10, 0x10010000
        li   s7, 1
        li   s8, 0x2545f491

# ---- New game: draw the field and a snake four squares long ----
new:    li   s0, 0
field:  andi t0, s0, 31
        srli t1, s0, 5
        li   a1, WALL
        li   a2, 1
        beqz t0, edge
        beqz t1, edge
        li   t2, 31
        beq  t0, t2, edge
        li   t2, 23
        beq  t1, t2, edge
        li   a1, GROUND
        li   a2, 0
edge:   mv   a0, s0
        call paint
        addi s0, s0, 1
        li   t0, 768
        blt  s0, t0, field

        li   s5, 0
        li   s1, 3
        li   s11, 3
        li   s2, -1
        li   s3, 0
        li   s0, 389            # row 12, column 5
grow:   addi s0, s0, 1
        call push
        li   t0, 393
        beq  s0, t0, ready
        slli t0, s0, 2          # all but the last square are body
        add  t0, t0, s10
        li   t1, BODY
        sw   t1, 0(t0)
        j    grow
ready:  call feed

# ---- One move ----
turn:   lw   s6, 4(s9)
wait:   lw   t0, 8(s9)          # buttons
        beqz t0, idle
        beqz s7, steer
        li   s7, 0              # first press starts a real game
        j    new
steer:  li   t1, 0
which:  andi t2, t0, 1
        bnez t2, found
        srli t0, t0, 1
        addi t1, t1, 1
        j    which
found:  xori t2, t1, 2
        beq  t2, s1, idle       # cannot turn straight back
        mv   s11, t1
idle:   li   t2, 60000          # clocks per move: faster as you score
        bnez s7, timed
        li   t2, 125000
        slli t3, s5, 11
        sub  t2, t2, t3
        li   t3, 65000
        bge  t2, t3, timed
        mv   t2, t3
timed:  lw   t0, 4(s9)
        sub  t0, t0, s6
        bltu t0, t2, wait

        beqz s7, go
        call think
go:     mv   s1, s11
        mv   a0, s1
        call ahead
        mv   s6, a0             # square we are moving to
        beq  s6, s4, eat

        slli t0, s3, 2          # drop the tail square
        li   t1, RING
        add  t0, t0, t1
        lw   a0, 0(t0)
        addi s3, s3, 1
        andi s3, s3, 1023
        li   a1, GROUND
        li   a2, 0
        call paint
        li   t0, TAKEN
        add  t0, t0, s6
        lbu  t0, 0(t0)
        bnez t0, crash
        call advance
        j    turn
eat:    call advance
        addi s5, s5, 1
        call feed
        j    turn

# ---- Game over: show the score, then wait for a button ----
crash:  mv   a0, s0
        li   a1, DEAD
        li   a2, 1
        call paint
        bnez s7, pause
        call score
pause:  lw   s6, 4(s9)
hold:   lw   t0, 4(s9)
        sub  t0, t0, s6
        li   t1, 300000         # ignore keys still held from the game
        bltu t0, t1, hold
        lw   t1, 8(s9)
        li   s7, 0
        bnez t1, again
        li   s7, 1
        li   t1, 3000000
        bltu t0, t1, hold
again:  j    new

# ---- Subroutines. s registers are global; t and a registers are scratch ----

# Colour square a0 with a1 and mark it taken or free with a2
paint:  slli t0, a0, 2
        add  t0, t0, s10
        sw   a1, 0(t0)
        li   t0, TAKEN
        add  t0, t0, a0
        sb   a2, 0(t0)
        ret

# Put the head on square s6 and turn the old head into body
advance:
        mv   s1, s11
        slli t0, s0, 2
        add  t0, t0, s10
        li   t1, BODY
        sw   t1, 0(t0)
        mv   s0, s6
# Add square s0 to the front of the snake
push:   addi s2, s2, 1
        andi s2, s2, 1023
        slli t0, s2, 2
        li   t1, RING
        add  t0, t0, t1
        sw   s0, 0(t0)
        mv   a0, s0
        li   a1, HEAD
        li   a2, 1
        j    paint

# a0 = square next to the head in direction a0
ahead:  la   t0, steps
        slli a0, a0, 2
        add  t0, t0, a0
        lw   a0, 0(t0)
        add  a0, a0, s0
        ret

# Choose a free random square for the food
feed:   slli t0, s8, 13
        xor  s8, s8, t0
        srli t0, s8, 17
        xor  s8, s8, t0
        slli t0, s8, 5
        xor  s8, s8, t0
        andi s4, s8, 1023
        li   t0, 768
        bge  s4, t0, feed
        li   t0, TAKEN
        add  t0, t0, s4
        lbu  t0, 0(t0)
        bnez t0, feed
        mv   a0, s4
        li   a1, FOOD
        li   a2, 0
        j    paint

# Self-play: head for the food, otherwise any free square
think:  mv   a6, ra
        andi t0, s0, 31
        andi t1, s4, 31
        li   a4, 1
        blt  t1, t0, sideways
        li   a4, 3
        blt  t0, t1, sideways
        j    upright
sideways:
        call try
upright:
        li   a4, 0
        srli t0, s0, 5
        srli t1, s4, 5
        blt  t1, t0, vertical
        li   a4, 2
vertical:
        beq  t0, t1, any
        call try
any:    li   a4, 3
other:  call try
        addi a4, a4, -1
        bgez a4, other
        jr   a6

# If direction a4 is free, choose it and return to think's caller
try:    mv   a5, ra
        mv   a0, a4
        call ahead
        li   t2, TAKEN
        add  t2, t2, a0
        lbu  t2, 0(t2)
        bnez t2, blocked
        mv   s11, a4
        jr   a6
blocked:
        jr   a5

# Draw the score in the middle of the field
score:  mv   a6, ra
        mv   a0, s5
        li   t0, 0              # tens
tens:   li   t1, 10
        blt  a0, t1, split
        addi a0, a0, -10
        addi t0, t0, 1
        j    tens
split:  mv   a5, a0
        mv   a0, t0
        li   a1, 300            # row 9, column 12
        call digit
        mv   a0, a5
        li   a1, 304
        call digit
        jr   a6

# Draw digit a0 (0 to 9) with its corner on square a1
digit:  la   t0, font
        slli a0, a0, 2
        add  t0, t0, a0
        lw   t0, 0(t0)
        li   t1, 5
line:   li   t2, 3
dot:    andi t3, t0, 1
        srli t0, t0, 1
        li   t4, GROUND
        beqz t3, dark
        li   t4, TEXT
dark:   slli t5, a1, 2
        add  t5, t5, s10
        sw   t4, 0(t5)
        addi a1, a1, 1
        addi t2, t2, -1
        bnez t2, dot
        addi a1, a1, 29
        addi t1, t1, -1
        bnez t1, line
        ret

steps:  .word -32, -1, 32, 1
# 3x5 dots, first dot in the lowest bit
font:   .word 0b111101101101111, 0b111010010011010, 0b111001111100111
        .word 0b111100111100111, 0b100100111101101, 0b111100111001111
        .word 0b111101111001111, 0b010010010100111, 0b111101111101111
        .word 0b111100111101111
