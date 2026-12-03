CREATE TABLE name_styles (
    user_id     uuid        PRIMARY KEY REFERENCES user_directory (user_id) ON DELETE CASCADE,
    colour      text        CHECK (colour IN ('ember', 'amber', 'mint', 'sky', 'iris', 'rose', 'lemon', 'lime', 'cobalt',
                                              'orchid', 'sand', 'frost', 'dawn', 'lagoon', 'nebula', 'aurora')),
    effect      text        NOT NULL DEFAULT 'none' CHECK (effect IN ('none', 'glow', 'shimmer', 'sparkle', 'glitch')),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (colour IS NOT NULL OR effect <> 'none')
);
