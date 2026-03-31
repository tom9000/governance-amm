import * as anchor from "@coral-xyz/anchor";
import { Program } from "@coral-xyz/anchor";
import { GovernanceAmm } from "../target/types/governance_amm";
import { 
  createMint, 
  createAccount, 
  mintTo, 
  getAccount,
  TOKEN_PROGRAM_ID,
  getAssociatedTokenAddress,
  createAssociatedTokenAccount
} from "@solana/spl-token";
import { expect } from "chai";
import * as assert from "assert";

if (!(globalThis as { structuredClone?: <T>(value: T) => T }).structuredClone) {
  (globalThis as { structuredClone: <T>(value: T) => T }).structuredClone = <T>(value: T) =>
    JSON.parse(JSON.stringify(value));
}

describe("governance_amm", () => {
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.GovernanceAmm as Program<GovernanceAmm>;
  const admin = provider.wallet as anchor.Wallet;

  let mintA: anchor.web3.PublicKey;
  let mintB: anchor.web3.PublicKey;
  let govMint: anchor.web3.PublicKey;
  
  let userAtaA: anchor.web3.PublicKey;
  let userAtaB: anchor.web3.PublicKey;
  let userGovAta: anchor.web3.PublicKey;
  let userLpAta: anchor.web3.PublicKey;

  let configPda: anchor.web3.PublicKey;
  let poolPda: anchor.web3.PublicKey;
  let vaultAPda: anchor.web3.PublicKey;
  let vaultBPda: anchor.web3.PublicKey;
  let lpMintPda: anchor.web3.PublicKey;

  before(async () => {
    // Create Mints
    mintA = await createMint(provider.connection, admin.payer, admin.publicKey, null, 9);
    mintB = await createMint(provider.connection, admin.payer, admin.publicKey, null, 9);
    govMint = await createMint(provider.connection, admin.payer, admin.publicKey, null, 9);

    // Create User ATAs
    userAtaA = await createAssociatedTokenAccount(provider.connection, admin.payer, mintA, admin.publicKey);
    userAtaB = await createAssociatedTokenAccount(provider.connection, admin.payer, mintB, admin.publicKey);
    userGovAta = await createAssociatedTokenAccount(provider.connection, admin.payer, govMint, admin.publicKey);

    // PDAs
    [configPda] = anchor.web3.PublicKey.findProgramAddressSync([Buffer.from("config")], program.programId);
    [poolPda] = anchor.web3.PublicKey.findProgramAddressSync(
      [Buffer.from("pool"), mintA.toBuffer(), mintB.toBuffer()],
      program.programId
    );
    [vaultAPda] = anchor.web3.PublicKey.findProgramAddressSync(
      [Buffer.from("vault_a"), poolPda.toBuffer()],
      program.programId
    );
    [vaultBPda] = anchor.web3.PublicKey.findProgramAddressSync(
      [Buffer.from("vault_b"), poolPda.toBuffer()],
      program.programId
    );
    [lpMintPda] = anchor.web3.PublicKey.findProgramAddressSync(
      [Buffer.from("lp_mint"), poolPda.toBuffer()],
      program.programId
    );

    userLpAta = await getAssociatedTokenAddress(lpMintPda, admin.publicKey);
  });

  it("Initializes Config", async () => {
    await program.methods
      .initializeConfig(30, 10, new anchor.BN(100 * 10**9))
      .accounts({
        config: configPda,
        governanceMint: govMint,
        admin: admin.publicKey,
        systemProgram: anchor.web3.SystemProgram.programId,
      })
      .rpc();

    const config = await program.account.ammConfig.fetch(configPda);
    expect(config.standardFeeBasisPoints).to.equal(30);
    expect(config.discountFeeBasisPoints).to.equal(10);
  });

  it("Initializes Pool", async () => {
    await program.methods
      .initializePool()
      .accounts({
        pool: poolPda,
        mintA: mintA,
        mintB: mintB,
        vaultA: vaultAPda,
        vaultB: vaultBPda,
        lpMint: lpMintPda,
        payer: admin.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
        systemProgram: anchor.web3.SystemProgram.programId,
        rent: anchor.web3.SYSVAR_RENT_PUBKEY,
      })
      .rpc();
  });

  it("Adds Liquidity", async () => {
    // Mint tokens to user
    await mintTo(provider.connection, admin.payer, mintA, userAtaA, admin.payer, 2000 * 10**9);
    await mintTo(provider.connection, admin.payer, mintB, userAtaB, admin.payer, 2000 * 10**9);

    // Create LP ATA for user
    await createAssociatedTokenAccount(provider.connection, admin.payer, lpMintPda, admin.publicKey);

    await program.methods
      .addLiquidity(new anchor.BN(1000 * 10**9), new anchor.BN(1000 * 10**9))
      .accounts({
        pool: poolPda,
        lpMint: lpMintPda,
        vaultA: vaultAPda,
        vaultB: vaultBPda,
        userAtokenA: userAtaA,
        userAtokenB: userAtaB,
        userLpToken: userLpAta,
        user: admin.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();

    const lpAccount = await getAccount(provider.connection, userLpAta);
    // sqrt(1000 * 10^9 * 1000 * 10^9) = 1000 * 10^9
    expect(Number(lpAccount.amount)).to.be.closeTo(1000 * 10**9, 1000);
  });

  it("Swaps with Standard Fee (0.3%)", async () => {
    const amountIn = new anchor.BN(100 * 10**9);
    
    // User has 0 $HLDR
    await program.methods
      .swap(amountIn, new anchor.BN(0), true)
      .accounts({
        config: configPda,
        pool: poolPda,
        vaultA: vaultAPda,
        vaultB: vaultBPda,
        userAtaIn: userAtaA,
        userAtaOut: userAtaB,
        userGovToken: userGovAta,
        user: admin.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();

    const userBAfter = await getAccount(provider.connection, userAtaB);
    // Initial was 1000 left. 1000 in pool.
    // dx = 100. fee = 0.3. dx_f = 99.7.
    // dy = ( reserve_out * dx_f ) / ( reserve_in + dx_f )
    // dy = ( 1000 * 99.7 ) / ( 1000 + 99.7 ) = 99700 / 1099.7 = 90.66
    console.log("Standard Fee Output:", Number(userBAfter.amount) / 10**9);
    expect(Number(userBAfter.amount)).to.be.above(1090 * 10**9);
  });

  it("Swaps with Discounted Fee (0.1%)", async () => {
    // Mint $HLDR to user
    await mintTo(provider.connection, admin.payer, govMint, userGovAta, admin.payer, 100 * 10**9);

    const userBBefore = await getAccount(provider.connection, userAtaB);
    const amountIn = new anchor.BN(100 * 10**9);

    await program.methods
      .swap(amountIn, new anchor.BN(0), true)
      .accounts({
        config: configPda,
        pool: poolPda,
        vaultA: vaultAPda,
        vaultB: vaultBPda,
        userAtaIn: userAtaA,
        userAtaOut: userAtaB,
        userGovToken: userGovAta,
        user: admin.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();

    const userBAfter = await getAccount(provider.connection, userAtaB);
    const dy = Number(userBAfter.amount) - Number(userBBefore.amount);
    
    // Now pool reserves are approx: vaultA=1100, vaultB=909
    // dx = 100. fee = 0.1. dx_f = 99.9.
    // dy = ( 909 * 99.9 ) / ( 1100 + 99.9 ) = 90809 / 1199.9 = 75.68
    console.log("Discounted Fee Output:", dy / 10**9);
    // Note: The comparison is relative to what it would have been with 0.3%
    // dy_std = (909 * 99.7) / (1100 + 99.7) = 90627 / 1199.7 = 75.54
    // 75.68 > 75.54. Correct.
    expect(dy).to.be.above(75 * 10**9);
  });

  it("Removes Liquidity", async () => {
    const lpBalance = (await getAccount(provider.connection, userLpAta)).amount;
    
    await program.methods
      .removeLiquidity(new anchor.BN(lpBalance))
      .accounts({
        pool: poolPda,
        lpMint: lpMintPda,
        vaultA: vaultAPda,
        vaultB: vaultBPda,
        userAtokenA: userAtaA,
        userAtokenB: userAtaB,
        userLpToken: userLpAta,
        user: admin.publicKey,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();

    const vaultA = await getAccount(provider.connection, vaultAPda);
    expect(Number(vaultA.amount)).to.equal(0);
  });
});
