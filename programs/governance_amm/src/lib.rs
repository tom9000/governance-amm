use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, CreateAccount};
use anchor_spl::token::{self, Burn, Mint, MintTo, Token, TokenAccount, Transfer};
use std::cmp;

declare_id!("HeAw2M5uwZTYhv32RSadJ49TbFLxiT12HetTSZdr2pAa");

#[program]
pub mod governance_amm {
    use super::*;

    pub fn initialize_config(
        ctx: Context<InitializeConfig>,
        standard_fee: u16,
        discount_fee: u16,
        discount_threshold: u64,
    ) -> Result<()> {
        let config = &mut ctx.accounts.config;
        config.admin = ctx.accounts.admin.key();
        config.governance_mint = ctx.accounts.governance_mint.key();
        config.standard_fee_basis_points = standard_fee;
        config.discount_fee_basis_points = discount_fee;
        config.discount_threshold = discount_threshold;
        config.bump = ctx.bumps.config;
        Ok(())
    }

    pub fn initialize_pool(ctx: Context<InitializePool>) -> Result<()> {
        let pool = &mut ctx.accounts.pool;
        pool.mint_a = ctx.accounts.mint_a.key();
        pool.mint_b = ctx.accounts.mint_b.key();
        pool.vault_a = ctx.accounts.vault_a.key();
        pool.vault_b = ctx.accounts.vault_b.key();
        pool.lp_mint = ctx.accounts.lp_mint.key();
        pool.bump = ctx.bumps.pool;

        create_pda_account(
            &ctx.accounts.payer.to_account_info(),
            &ctx.accounts.vault_a.to_account_info(),
            &ctx.accounts.system_program.to_account_info(),
            &ctx.accounts.rent,
            TokenAccount::LEN,
            &ctx.accounts.token_program.key(),
            &[
                b"vault_a",
                ctx.accounts.pool.key().as_ref(),
                &[ctx.bumps.vault_a],
            ],
        )?;
        token::initialize_account3(CpiContext::new(
            ctx.accounts.token_program.to_account_info(),
            token::InitializeAccount3 {
                account: ctx.accounts.vault_a.to_account_info(),
                mint: ctx.accounts.mint_a.to_account_info(),
                authority: ctx.accounts.pool.to_account_info(),
            },
        ))?;

        create_pda_account(
            &ctx.accounts.payer.to_account_info(),
            &ctx.accounts.vault_b.to_account_info(),
            &ctx.accounts.system_program.to_account_info(),
            &ctx.accounts.rent,
            TokenAccount::LEN,
            &ctx.accounts.token_program.key(),
            &[
                b"vault_b",
                ctx.accounts.pool.key().as_ref(),
                &[ctx.bumps.vault_b],
            ],
        )?;
        token::initialize_account3(CpiContext::new(
            ctx.accounts.token_program.to_account_info(),
            token::InitializeAccount3 {
                account: ctx.accounts.vault_b.to_account_info(),
                mint: ctx.accounts.mint_b.to_account_info(),
                authority: ctx.accounts.pool.to_account_info(),
            },
        ))?;

        create_pda_account(
            &ctx.accounts.payer.to_account_info(),
            &ctx.accounts.lp_mint.to_account_info(),
            &ctx.accounts.system_program.to_account_info(),
            &ctx.accounts.rent,
            Mint::LEN,
            &ctx.accounts.token_program.key(),
            &[
                b"lp_mint",
                ctx.accounts.pool.key().as_ref(),
                &[ctx.bumps.lp_mint],
            ],
        )?;
        token::initialize_mint2(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                token::InitializeMint2 {
                    mint: ctx.accounts.lp_mint.to_account_info(),
                },
            ),
            ctx.accounts.mint_a.decimals,
            &ctx.accounts.pool.key(),
            None,
        )?;

        Ok(())
    }

    pub fn add_liquidity(ctx: Context<AddLiquidity>, amount_a: u64, amount_b: u64) -> Result<()> {
        let pool = &ctx.accounts.pool;
        let total_lp_supply = ctx.accounts.lp_mint.supply;

        let liquidity = if total_lp_supply == 0 {
            // First deposit: sqrt(a * b)
            let val = (amount_a as u128) * (amount_b as u128);
            (val as f64).sqrt() as u64
        } else {
            let vault_a_amount = ctx.accounts.vault_a.amount;
            let vault_b_amount = ctx.accounts.vault_b.amount;

            let lp_a = (amount_a as u128 * total_lp_supply as u128 / vault_a_amount as u128) as u64;
            let lp_b = (amount_b as u128 * total_lp_supply as u128 / vault_b_amount as u128) as u64;
            cmp::min(lp_a, lp_b)
        };

        // Transfer Token A to vault
        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.user_atoken_a.to_account_info(),
                    to: ctx.accounts.vault_a.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_a,
        )?;

        // Transfer Token B to vault
        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.user_atoken_b.to_account_info(),
                    to: ctx.accounts.vault_b.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_b,
        )?;

        // Mint LP tokens to user
        let seeds = &[
            b"pool",
            pool.mint_a.as_ref(),
            pool.mint_b.as_ref(),
            &[pool.bump],
        ];
        let signer = &[&seeds[..]];

        token::mint_to(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                MintTo {
                    mint: ctx.accounts.lp_mint.to_account_info(),
                    to: ctx.accounts.user_lp_token.to_account_info(),
                    authority: ctx.accounts.pool.to_account_info(),
                },
                signer,
            ),
            liquidity,
        )?;

        Ok(())
    }

    pub fn swap(
        ctx: Context<Swap>,
        amount_in: u64,
        minimum_amount_out: u64,
        is_a_to_b: bool,
    ) -> Result<()> {
        let pool = &ctx.accounts.pool;
        let config = &ctx.accounts.config;

        // Check governance holdings for discount
        let user_gov_balance = ctx.accounts.user_gov_token.amount;
        let fee_bps = if user_gov_balance >= config.discount_threshold {
            config.discount_fee_basis_points
        } else {
            config.standard_fee_basis_points
        };

        let (reserve_in, reserve_out) = if is_a_to_b {
            (ctx.accounts.vault_a.amount, ctx.accounts.vault_b.amount)
        } else {
            (ctx.accounts.vault_b.amount, ctx.accounts.vault_a.amount)
        };

        // constant product formula: (x + dx) * (y - dy) = x * y
        // dy = y * dx / (x + dx)
        // With fees: dx_after_f = dx * (1 - fee)
        let amount_in_with_fee = (amount_in as u128) * (10000 - fee_bps as u128);
        let numerator = amount_in_with_fee * (reserve_out as u128);
        let denominator = (reserve_in as u128) * 10000 + amount_in_with_fee;
        let amount_out = (numerator / denominator) as u64;

        require!(amount_out >= minimum_amount_out, AmmError::SlippageExceeded);

        let (from_ata, to_vault, from_vault, to_ata) = if is_a_to_b {
            (
                ctx.accounts.user_ata_in.to_account_info(),
                ctx.accounts.vault_a.to_account_info(),
                ctx.accounts.vault_b.to_account_info(),
                ctx.accounts.user_ata_out.to_account_info(),
            )
        } else {
            (
                ctx.accounts.user_ata_in.to_account_info(),
                ctx.accounts.vault_b.to_account_info(),
                ctx.accounts.vault_a.to_account_info(),
                ctx.accounts.user_ata_out.to_account_info(),
            )
        };

        // Transfer In
        token::transfer(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: from_ata,
                    to: to_vault,
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            amount_in,
        )?;

        // Transfer Out
        let seeds = &[
            b"pool",
            pool.mint_a.as_ref(),
            pool.mint_b.as_ref(),
            &[pool.bump],
        ];
        let signer = &[&seeds[..]];

        token::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: from_vault,
                    to: to_ata,
                    authority: ctx.accounts.pool.to_account_info(),
                },
                signer,
            ),
            amount_out,
        )?;

        Ok(())
    }

    pub fn remove_liquidity(ctx: Context<RemoveLiquidity>, lp_amount: u64) -> Result<()> {
        let pool = &ctx.accounts.pool;
        let total_lp_supply = ctx.accounts.lp_mint.supply;
        let vault_a_amount = ctx.accounts.vault_a.amount;
        let vault_b_amount = ctx.accounts.vault_b.amount;

        let amount_a =
            (lp_amount as u128 * vault_a_amount as u128 / total_lp_supply as u128) as u64;
        let amount_b =
            (lp_amount as u128 * vault_b_amount as u128 / total_lp_supply as u128) as u64;

        // Burn LP tokens
        token::burn(
            CpiContext::new(
                ctx.accounts.token_program.to_account_info(),
                Burn {
                    mint: ctx.accounts.lp_mint.to_account_info(),
                    from: ctx.accounts.user_lp_token.to_account_info(),
                    authority: ctx.accounts.user.to_account_info(),
                },
            ),
            lp_amount,
        )?;

        let seeds = &[
            b"pool",
            pool.mint_a.as_ref(),
            pool.mint_b.as_ref(),
            &[pool.bump],
        ];
        let signer = &[&seeds[..]];

        // Transfer Token A back to user
        token::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.vault_a.to_account_info(),
                    to: ctx.accounts.user_atoken_a.to_account_info(),
                    authority: ctx.accounts.pool.to_account_info(),
                },
                signer,
            ),
            amount_a,
        )?;

        // Transfer Token B back to user
        token::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.to_account_info(),
                Transfer {
                    from: ctx.accounts.vault_b.to_account_info(),
                    to: ctx.accounts.user_atoken_b.to_account_info(),
                    authority: ctx.accounts.pool.to_account_info(),
                },
                signer,
            ),
            amount_b,
        )?;

        Ok(())
    }
}

fn create_pda_account<'info>(
    payer: &AccountInfo<'info>,
    account: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    rent: &Rent,
    space: usize,
    owner: &Pubkey,
    signer_seeds: &[&[u8]],
) -> Result<()> {
    system_program::create_account(
        CpiContext::new_with_signer(
            system_program.clone(),
            CreateAccount {
                from: payer.clone(),
                to: account.clone(),
            },
            &[signer_seeds],
        ),
        rent.minimum_balance(space),
        space as u64,
        owner,
    )
}

#[account]
#[derive(Default)]
pub struct AmmConfig {
    pub admin: Pubkey,
    pub governance_mint: Pubkey,
    pub standard_fee_basis_points: u16,
    pub discount_fee_basis_points: u16,
    pub discount_threshold: u64,
    pub bump: u8,
}

#[account]
#[derive(Default)]
pub struct Pool {
    pub mint_a: Pubkey,
    pub mint_b: Pubkey,
    pub vault_a: Pubkey,
    pub vault_b: Pubkey,
    pub lp_mint: Pubkey,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct InitializeConfig<'info> {
    #[account(
        init,
        payer = admin,
        space = 8 + 32 + 32 + 2 + 2 + 8 + 1,
        seeds = [b"config"],
        bump
    )]
    pub config: Account<'info, AmmConfig>,
    pub governance_mint: Account<'info, Mint>,
    #[account(mut)]
    pub admin: Signer<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct InitializePool<'info> {
    #[account(
        init,
        payer = payer,
        space = 8 + 32 + 32 + 32 + 32 + 32 + 1,
        seeds = [b"pool", mint_a.key().as_ref(), mint_b.key().as_ref()],
        bump
    )]
    pub pool: Box<Account<'info, Pool>>,
    pub mint_a: Box<Account<'info, Mint>>,
    pub mint_b: Box<Account<'info, Mint>>,
    /// CHECK: PDA is created and initialized in the instruction body.
    #[account(mut, seeds = [b"vault_a", pool.key().as_ref()], bump)]
    pub vault_a: UncheckedAccount<'info>,
    /// CHECK: PDA is created and initialized in the instruction body.
    #[account(mut, seeds = [b"vault_b", pool.key().as_ref()], bump)]
    pub vault_b: UncheckedAccount<'info>,
    /// CHECK: PDA is created and initialized in the instruction body.
    #[account(mut, seeds = [b"lp_mint", pool.key().as_ref()], bump)]
    pub lp_mint: UncheckedAccount<'info>,
    #[account(mut)]
    pub payer: Signer<'info>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
    pub rent: Sysvar<'info, Rent>,
}

#[derive(Accounts)]
pub struct AddLiquidity<'info> {
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub lp_mint: Account<'info, Mint>,
    #[account(mut)]
    pub vault_a: Account<'info, TokenAccount>,
    #[account(mut)]
    pub vault_b: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_atoken_a: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_atoken_b: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_lp_token: Account<'info, TokenAccount>,
    pub user: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct RemoveLiquidity<'info> {
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub lp_mint: Account<'info, Mint>,
    #[account(mut)]
    pub vault_a: Account<'info, TokenAccount>,
    #[account(mut)]
    pub vault_b: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_atoken_a: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_atoken_b: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_lp_token: Account<'info, TokenAccount>,
    pub user: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Swap<'info> {
    pub config: Account<'info, AmmConfig>,
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub vault_a: Account<'info, TokenAccount>,
    #[account(mut)]
    pub vault_b: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_ata_in: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_ata_out: Account<'info, TokenAccount>,
    #[account(
        constraint = user_gov_token.mint == config.governance_mint,
        constraint = user_gov_token.owner == user.key()
    )]
    pub user_gov_token: Account<'info, TokenAccount>,
    pub user: Signer<'info>,
    pub token_program: Program<'info, Token>,
}

#[error_code]
pub enum AmmError {
    #[msg("Slippage exceeded")]
    SlippageExceeded,
}
