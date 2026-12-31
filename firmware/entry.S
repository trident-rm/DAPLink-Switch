#if CHIP == 208
// At 0xc252 the main loop owns all registers. Keep its live caller-saved
// registers intact. The displaced two instructions overwrite a4 and a5.
.section .text.main208,"ax",@progbits
.global main208
main208:
    lui a4, 0x20010
    lbu a5, -128(a4)
    beqz a5, 1f
    addi sp, sp, -64
    sw ra,  0(sp)
    sw t0,  4(sp)
    sw t1,  8(sp)
    sw t2, 12(sp)
    sw t3, 16(sp)
    sw t4, 20(sp)
    sw t5, 24(sp)
    sw t6, 28(sp)
    sw a0, 32(sp)
    sw a1, 36(sp)
    sw a2, 40(sp)
    sw a3, 44(sp)
    sw a6, 48(sp)
    sw a7, 52(sp)
    call service
    lw ra,  0(sp)
    lw t0,  4(sp)
    lw t1,  8(sp)
    lw t2, 12(sp)
    lw t3, 16(sp)
    lw t4, 20(sp)
    lw t5, 24(sp)
    lw t6, 28(sp)
    lw a0, 32(sp)
    lw a1, 36(sp)
    lw a2, 40(sp)
    lw a3, 44(sp)
    lw a6, 48(sp)
    lw a7, 52(sp)
    addi sp, sp, 64
1:
    lbu a4, 20(s1)
    li a5, 1
    j resume208

// Allow management replies out over SPI even in slave mode.
.global spi_filter
spi_filter:
    li a5, 0x9d
    beq a4, a5, 2f
    li a5, 0x82
    beq a4, a5, 2f
    li a5, 0x83
2:
    j resume_filter
#endif
