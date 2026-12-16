-- What a person declared in onboarding's steps 2 to 7, one row per person, made by their first
-- answer; each answer null until given (BAR-96 spec §3.5, §3.15). Their progress and display
-- currency live in `user_settings`, which every write here locks first.
--
-- Each CHECK holds the whole rule of the domain type its columns map to, so that every row the
-- table takes reads: the onboarding screens read the row, and one that does not read would answer
-- every one of them 503. A list of codes holds the codes of its catalog (ADR-0042), as a CHECK
-- rather than an enum type, for the reason `user_settings.language` gives; each code at most once,
-- since a list with a repeat is not one `Picks` takes; and is one-dimensional from index 1, the
-- only array the adapter reads. `<@` also refuses a null in the list. A code Barras stops offering
-- stays in its CHECK, so that a row that holds it reads. Adding a code widens both the list and the
-- terms that keep it once.

CREATE TABLE barras.financial_profiles (
    -- Answers mean nothing without their account: whichever way an account is deleted, its row
    -- goes with it, and never blocks the deletion.
    user_id uuid PRIMARY KEY REFERENCES barras.users (id) ON DELETE CASCADE,
    -- Step 2: the cryptos the person holds, the codes of `Crypto`, in the order picked; empty when
    -- they hold none.
    cryptos text[] NULL CHECK (
        array_ndims(cryptos) = 1 AND array_lower(cryptos, 1) = 1
        AND cryptos <@ ARRAY['btc', 'eth', 'usdt', 'usdc', 'sol', 'other']
        AND cardinality(array_positions(cryptos, 'btc')) <= 1
        AND cardinality(array_positions(cryptos, 'eth')) <= 1
        AND cardinality(array_positions(cryptos, 'usdt')) <= 1
        AND cardinality(array_positions(cryptos, 'usdc')) <= 1
        AND cardinality(array_positions(cryptos, 'sol')) <= 1
        AND cardinality(array_positions(cryptos, 'other')) <= 1
    ),
    -- Step 2: their interest in stocks, a code of `StockInterest`.
    stock_interest text NULL
        CHECK (stock_interest IN ('already_invest', 'interested', 'not_now')),
    -- Step 3: the banks, wallets and exchanges they use, the codes of `Institution`, in the order
    -- picked; empty when they use none.
    institutions text[] NULL CHECK (
        array_ndims(institutions) = 1 AND array_lower(institutions, 1) = 1
        AND institutions <@ ARRAY[
            'bancolombia', 'davivienda', 'banco_de_bogota', 'bbva', 'scotiabank_colpatria', 'nu',
            'nequi', 'daviplata', 'lulo_bank', 'rappipay', 'binance', 'bitso', 'buda', 'trii',
            'other'
        ]
        AND cardinality(array_positions(institutions, 'bancolombia')) <= 1
        AND cardinality(array_positions(institutions, 'davivienda')) <= 1
        AND cardinality(array_positions(institutions, 'banco_de_bogota')) <= 1
        AND cardinality(array_positions(institutions, 'bbva')) <= 1
        AND cardinality(array_positions(institutions, 'scotiabank_colpatria')) <= 1
        AND cardinality(array_positions(institutions, 'nu')) <= 1
        AND cardinality(array_positions(institutions, 'nequi')) <= 1
        AND cardinality(array_positions(institutions, 'daviplata')) <= 1
        AND cardinality(array_positions(institutions, 'lulo_bank')) <= 1
        AND cardinality(array_positions(institutions, 'rappipay')) <= 1
        AND cardinality(array_positions(institutions, 'binance')) <= 1
        AND cardinality(array_positions(institutions, 'bitso')) <= 1
        AND cardinality(array_positions(institutions, 'buda')) <= 1
        AND cardinality(array_positions(institutions, 'trii')) <= 1
        AND cardinality(array_positions(institutions, 'other')) <= 1
    ),
    -- Step 4: the monthly income, net and, when given, gross, in a currency of the list.
    income_currency text NULL REFERENCES barras.currencies (code),
    net_income numeric(20, 2) NULL,
    gross_income numeric(20, 2) NULL,
    -- Step 5: the kinds of the fixed expenses, the codes of `ExpenseKind`, in the order picked,
    -- and their monthly total, in a currency of the list.
    fixed_expense_kinds text[] NULL CHECK (
        array_ndims(fixed_expense_kinds) = 1 AND array_lower(fixed_expense_kinds, 1) = 1
        AND fixed_expense_kinds <@ ARRAY[
            'housing', 'utilities', 'groceries', 'transport', 'internet_and_phone', 'health',
            'education', 'debt', 'subscriptions', 'insurance', 'other'
        ]
        AND cardinality(array_positions(fixed_expense_kinds, 'housing')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'utilities')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'groceries')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'transport')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'internet_and_phone')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'health')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'education')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'debt')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'subscriptions')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'insurance')) <= 1
        AND cardinality(array_positions(fixed_expense_kinds, 'other')) <= 1
    ),
    fixed_expenses_currency text NULL REFERENCES barras.currencies (code),
    fixed_expenses_total numeric(20, 2) NULL,
    -- Step 6: the budget plan, a code of `BudgetPlan`, and its split, whole percentages. A fixed
    -- plan's own split is stored with it, so that the four come together and SQL that reads the
    -- split needs no list of the plans.
    budget_plan text NULL CHECK (budget_plan IN ('balanced', 'saver', 'investor', 'custom')),
    spending_percent smallint NULL,
    saving_percent smallint NULL,
    investing_percent smallint NULL,
    -- Step 7: the goals, the codes of `Goal`, in the order picked: one to four, as `Goals` takes.
    goals text[] NULL CHECK (
        array_ndims(goals) = 1 AND array_lower(goals, 1) = 1
        AND goals <@ ARRAY['control_spending', 'save_for_goal', 'grow_money', 'get_out_of_debt']
        AND cardinality(goals) BETWEEN 1 AND 4
        AND cardinality(array_positions(goals, 'control_spending')) <= 1
        AND cardinality(array_positions(goals, 'save_for_goal')) <= 1
        AND cardinality(array_positions(goals, 'grow_money')) <= 1
        AND cardinality(array_positions(goals, 'get_out_of_debt')) <= 1
    ),
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- `Income::new`: no income at all, or a currency and a net above zero, with a gross, when
    -- given, at least the net. Named, since it spans three columns.
    CONSTRAINT financial_profiles_income_check CHECK (
        (income_currency IS NULL AND net_income IS NULL AND gross_income IS NULL)
        OR (
            income_currency IS NOT NULL AND net_income IS NOT NULL AND net_income > 0
            AND (gross_income IS NULL OR gross_income >= net_income)
        )
    ),
    -- `FixedExpenses::new`: no answer at all, or the kinds, possibly none, a currency and a total
    -- above zero. Named, since it spans three columns.
    CONSTRAINT financial_profiles_fixed_expenses_check CHECK (
        (
            fixed_expense_kinds IS NULL AND fixed_expenses_currency IS NULL
            AND fixed_expenses_total IS NULL
        )
        OR (
            fixed_expense_kinds IS NOT NULL AND fixed_expenses_currency IS NOT NULL
            AND fixed_expenses_total IS NOT NULL AND fixed_expenses_total > 0
        )
    ),
    -- `PlanChoice::new`: no plan at all, or a plan with its three shares, each a multiple of 5 from
    -- 0 to 60, that add up to 100, a fixed plan's those of `BudgetPlan::split`. Named, since it
    -- spans four columns.
    CONSTRAINT financial_profiles_split_check CHECK (
        (
            budget_plan IS NULL AND spending_percent IS NULL AND saving_percent IS NULL
            AND investing_percent IS NULL
        )
        OR (
            budget_plan IS NOT NULL AND spending_percent IS NOT NULL
            AND saving_percent IS NOT NULL AND investing_percent IS NOT NULL
            AND spending_percent BETWEEN 0 AND 60 AND spending_percent % 5 = 0
            AND saving_percent BETWEEN 0 AND 60 AND saving_percent % 5 = 0
            AND investing_percent BETWEEN 0 AND 60 AND investing_percent % 5 = 0
            AND spending_percent + saving_percent + investing_percent = 100
            AND (
                budget_plan = 'custom'
                OR (budget_plan, spending_percent, saving_percent, investing_percent) IN (
                    ('balanced', 60, 25, 15), ('saver', 55, 35, 10), ('investor', 55, 15, 30)
                )
            )
        )
    )
);
