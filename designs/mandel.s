# Draws the Mandelbrot set as text on the RISC-V core.
# Numbers are fixed point with 10 fraction bits. RV32I has no multiply
# instruction, so 'mul' below does it with shifts and adds.
        .equ IO, 0x10000000
start:  li   sp, 0x2000
        la   a0, title
        call puts
        li   s0, -1200          # ci
row:    li   s1, -2150          # cr
col:    li   s2, 0              # zr
        li   s3, 0              # zi
        li   s4, 0              # iterations
iter:   mv   a0, s2
        mv   a1, s2
        call mul
        mv   s5, a0             # zr^2
        mv   a0, s3
        mv   a1, s3
        call mul
        mv   s6, a0             # zi^2
        add  t0, s5, s6
        li   t1, 4096
        bge  t0, t1, plot       # |z| > 2: escaped
        mv   a0, s2
        mv   a1, s3
        call mul
        slli a0, a0, 1
        add  s3, a0, s0
        sub  s2, s5, s6
        add  s2, s2, s1
        addi s4, s4, 1
        li   t0, 22
        blt  s4, t0, iter
plot:   srli t0, s4, 1
        la   t1, shades
        add  t1, t1, t0
        lbu  a0, 0(t1)
        call putc
        addi s1, s1, 52
        li   t0, 1000
        blt  s1, t0, col
        li   a0, 10
        call putc
        addi s0, s0, 115
        li   t0, 1210
        blt  s0, t0, row
        la   a0, done
        call puts
        ebreak

# a0 = (a0 * a1) >> 10, signed
mul:    li   t2, 0
        bgez a1, pos
        neg  a1, a1
        neg  a0, a0
pos:    andi t0, a1, 1
        beqz t0, skip
        add  t2, t2, a0
skip:   slli a0, a0, 1
        srli a1, a1, 1
        bnez a1, pos
        srai a0, t2, 10
        ret

putc:   li   t0, IO
        sw   a0, 0(t0)
        ret

puts:   li   t0, IO
next:   lbu  t1, 0(a0)
        beqz t1, end
        sw   t1, 0(t0)
        addi a0, a0, 1
        j    next
end:    ret

shades: .ascii " .,:;-=+*#%@"
title:  .asciz "Hello from a RISC-V core built out of LUTs!\n\n"
done:   .asciz "\nDone.\n"
