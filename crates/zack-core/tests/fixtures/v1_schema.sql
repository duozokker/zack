-- The tables the v1 import reads, taken from the real v1 schema without keys and indexes.
-- Only the default of actor.wake_after differs, it pointed at a table that is not here.
CREATE TYPE actor_kind AS ENUM ('human','agent');
CREATE TYPE comment_kind AS ENUM ('comment','blocker','suggestion','answer');
CREATE TYPE doc_entry_kind AS ENUM ('note','decision','learning','correction');
CREATE TYPE doc_entry_review AS ENUM ('accepted','pending','rejected','reverted');
CREATE TYPE doc_kind AS ENUM ('note','entity','playbook');
CREATE TYPE link_kind AS ENUM ('blocks','relates');
CREATE TYPE project_side AS ENUM ('sales','produkt');
CREATE TYPE project_tier AS ENUM ('firma','produkt','beratung');
CREATE TYPE role AS ENUM ('owner','member');
CREATE TYPE task_priority AS ENUM ('low','mid','high');
CREATE TYPE task_status AS ENUM ('draft','backlog','todo','doing','review','done','trash');
CREATE TYPE task_weight AS ENUM ('big','hard','easy');
CREATE TABLE actor (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    kind actor_kind NOT NULL,
    handle text NOT NULL,
    name text NOT NULL,
    user_id text,
    owner_id uuid,
    role role DEFAULT 'member'::role NOT NULL,
    color text,
    slack_user_id text,
    disabled_at timestamp with time zone,
    hourly_rate_cents integer,
    cost_rate_cents integer,
    daily_capacity_minutes integer,
    invite_email text,
    removed_at timestamp with time zone,
    autonomy_preset text,
    action_policy jsonb,
    capability_profile jsonb,
    worker_delivery jsonb,
    run_default jsonb,
    workspace_run_default jsonb,
    work_from text,
    language text,
    wake_after bigint DEFAULT 0 NOT NULL,
    wake_enabled boolean DEFAULT true NOT NULL,
    CONSTRAINT actor_daily_capacity CHECK (((daily_capacity_minutes >= 0) AND (daily_capacity_minutes <= 1440))),
    CONSTRAINT actor_time_rates CHECK (((hourly_rate_cents >= 0) AND (cost_rate_cents >= 0)))
);
CREATE TABLE api_token (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    actor_id uuid NOT NULL,
    name text NOT NULL,
    prefix text NOT NULL,
    token_hash text NOT NULL,
    last_used_at timestamp with time zone,
    revoked_at timestamp with time zone,
    app_session boolean DEFAULT false NOT NULL
);
CREATE TABLE comment (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    task_id uuid NOT NULL,
    author_id uuid NOT NULL,
    kind comment_kind DEFAULT 'comment'::comment_kind NOT NULL,
    body text NOT NULL,
    patch jsonb,
    resolved_at timestamp with time zone,
    resolved_by uuid,
    from_meeting boolean DEFAULT false NOT NULL
);
CREATE TABLE doc (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    slug text NOT NULL,
    title text NOT NULL,
    body_md text DEFAULT ''::text NOT NULL,
    project_id uuid,
    parent_id uuid,
    sort integer DEFAULT 0 NOT NULL,
    created_by uuid NOT NULL,
    updated_by uuid NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    archived_at timestamp with time zone,
    kind doc_kind DEFAULT 'note'::doc_kind NOT NULL,
    entity_type text,
    owner_id uuid,
    draft boolean DEFAULT false NOT NULL,
    stand_md text,
    stand_updated_at timestamp with time zone,
    stand_updated_by uuid,
    stand_sources text[] DEFAULT '{}'::text[] NOT NULL,
    agent_notes text,
    agent_notes_updated_at timestamp with time zone,
    agent_notes_updated_by uuid,
    verified_at timestamp with time zone,
    verified_by uuid,
    verify_every_days integer,
    stale_flagged_at timestamp with time zone,
    faded_at timestamp with time zone,
    aliases text[] DEFAULT '{}'::text[] NOT NULL,
    playbook jsonb,
    import_id uuid,
    fixed boolean DEFAULT false NOT NULL,
    fact_checked_at timestamp with time zone,
    fact_flag text
);
CREATE TABLE doc_entry (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    doc_id uuid NOT NULL,
    at timestamp with time zone NOT NULL,
    kind doc_entry_kind DEFAULT 'note'::doc_entry_kind NOT NULL,
    text text NOT NULL,
    source text NOT NULL,
    source_ref text,
    quote text,
    said_by text,
    status text,
    confidence numeric,
    review_state doc_entry_review DEFAULT 'accepted'::doc_entry_review NOT NULL,
    reviewed_by uuid,
    reviewed_at timestamp with time zone,
    import_id uuid,
    superseded_by_id uuid,
    actor_id uuid NOT NULL
);
CREATE TABLE doc_version (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    doc_id uuid NOT NULL,
    title text NOT NULL,
    body_md text NOT NULL,
    actor_id uuid NOT NULL,
    at timestamp with time zone NOT NULL,
    stand_md text,
    agent_notes text
);
CREATE TABLE file (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    name text NOT NULL,
    mime text NOT NULL,
    size integer NOT NULL,
    data bytea NOT NULL,
    created_by uuid NOT NULL,
    deleted_at timestamp with time zone,
    owner_only boolean DEFAULT false NOT NULL,
    CONSTRAINT file_size CHECK (((size = octet_length(data)) AND (size <= 10485760)))
);
CREATE TABLE key_bundle (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    owner_id uuid NOT NULL,
    name text NOT NULL,
    purpose text NOT NULL,
    variables text[] NOT NULL,
    rotation_url text,
    machines text[] NOT NULL,
    roles text[] DEFAULT '{}'::text[] NOT NULL,
    groups uuid[] DEFAULT '{}'::uuid[] NOT NULL,
    always_ask boolean DEFAULT false NOT NULL,
    aliases jsonb DEFAULT '{}'::jsonb NOT NULL,
    low_risk boolean DEFAULT false NOT NULL,
    revision integer DEFAULT 1 NOT NULL,
    standing uuid[] DEFAULT '{}'::uuid[] NOT NULL,
    rules jsonb DEFAULT '{}'::jsonb NOT NULL,
    archived_at timestamp with time zone
);
CREATE TABLE key_group (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    name text NOT NULL,
    members uuid[] NOT NULL
);
CREATE TABLE key_version (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    bundle_id uuid NOT NULL,
    name text NOT NULL,
    version integer NOT NULL,
    ciphertext text NOT NULL,
    wrapped text NOT NULL
);
CREATE TABLE key_workspace (
    singleton boolean DEFAULT true NOT NULL,
    identity uuid DEFAULT gen_random_uuid() NOT NULL,
    CONSTRAINT key_workspace_singleton CHECK (singleton)
);
CREATE TABLE project (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    slug text NOT NULL,
    name text NOT NULL,
    tier project_tier NOT NULL,
    parent_id uuid,
    focus project_side,
    status_text text,
    status_at timestamp with time zone,
    status_by uuid,
    color text,
    sort integer DEFAULT 0 NOT NULL,
    archived_at timestamp with time zone,
    client_id uuid,
    billable boolean DEFAULT false NOT NULL,
    hourly_rate_cents integer,
    budget_minutes integer,
    external_ref text,
    note text,
    budget_cents integer,
    budget_monthly boolean DEFAULT false NOT NULL,
    dormant_at timestamp with time zone,
    last_activity_at timestamp with time zone,
    health text,
    CONSTRAINT project_budget_cents CHECK ((budget_cents >= 0)),
    CONSTRAINT project_health CHECK (((health IS NULL) OR (health = ANY (ARRAY['on_track'::text, 'at_risk'::text, 'off_track'::text])))),
    CONSTRAINT project_time_values CHECK (((hourly_rate_cents >= 0) AND (budget_minutes >= 0)))
);
CREATE TABLE removed_login (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    email text NOT NULL
);
CREATE TABLE task (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    num integer NOT NULL,
    title text NOT NULL,
    body text,
    project_id uuid,
    side project_side,
    weight task_weight DEFAULT 'easy'::task_weight NOT NULL,
    priority task_priority DEFAULT 'mid'::task_priority NOT NULL,
    status task_status NOT NULL,
    assignee_id uuid,
    creator_id uuid NOT NULL,
    planned_on date,
    due_on date,
    expires_at timestamp with time zone,
    options text[],
    answer text,
    answer_by uuid,
    blocker text,
    tags text[] DEFAULT '{}'::text[] NOT NULL,
    source_id uuid,
    approved_by uuid,
    approved_at timestamp with time zone,
    done_at timestamp with time zone,
    trashed_at timestamp with time zone,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    asked_by uuid,
    idea_id uuid,
    experiment_id uuid,
    stand jsonb,
    clarifications jsonb,
    uncertain_run_id uuid,
    run_preference jsonb,
    assigned_by uuid,
    assignment_taken_at timestamp with time zone,
    previous_run jsonb,
    multiple boolean DEFAULT false NOT NULL,
    selections text[],
    unconfirmed boolean DEFAULT false NOT NULL,
    playbook_doc_id uuid,
    import_id uuid,
    from_meeting boolean DEFAULT false NOT NULL
);
CREATE TABLE task_link (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    from_id uuid NOT NULL,
    to_id uuid NOT NULL,
    kind link_kind NOT NULL,
    created_by uuid NOT NULL,
    CONSTRAINT link_distinct_tasks CHECK ((from_id <> to_id))
);
ALTER TABLE task ALTER COLUMN num ADD GENERATED BY DEFAULT AS IDENTITY (
    SEQUENCE NAME task_num_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1
);
CREATE TABLE "user" (
    id text NOT NULL,
    name text NOT NULL,
    email text NOT NULL,
    email_verified boolean DEFAULT false NOT NULL,
    image text,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL
);
CREATE TABLE workspace_setting (
    id uuid DEFAULT '00000000-0000-4000-8000-000000000002'::uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    ai_budget_cents integer DEFAULT 3000 NOT NULL,
    ai_tier_models jsonb DEFAULT '{}'::jsonb NOT NULL,
    ai_notices jsonb DEFAULT '{}'::jsonb NOT NULL,
    ai_problem text,
    ai_problem_at timestamp with time zone,
    CONSTRAINT workspace_setting_ai_budget CHECK (((ai_budget_cents >= 0) AND (ai_budget_cents <= 10000000))),
    CONSTRAINT workspace_setting_singleton CHECK ((id = '00000000-0000-4000-8000-000000000002'::uuid))
);
CREATE TABLE crm_contact (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    project_id uuid NOT NULL,
    name text NOT NULL,
    company text,
    role text,
    email text,
    phone text,
    stage text DEFAULT 'lead'::text NOT NULL,
    value_cents integer,
    next_step text,
    next_step_on text,
    owner_id uuid,
    notes text,
    created_by uuid,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    archived_at timestamp with time zone,
    next_task_id uuid,
    CONSTRAINT crm_contact_stage CHECK ((stage = ANY (ARRAY['lead'::text, 'contacted'::text, 'meeting'::text, 'proposal'::text, 'won'::text, 'lost'::text])))
);
CREATE TABLE crm_interaction (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    contact_id uuid NOT NULL,
    project_id uuid NOT NULL,
    kind text DEFAULT 'meeting'::text NOT NULL,
    title text NOT NULL,
    summary text,
    occurred_at timestamp with time zone DEFAULT now() NOT NULL,
    meeting_id uuid,
    task_id uuid,
    actor_id uuid,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT crm_interaction_kind CHECK ((kind = ANY (ARRAY['meeting'::text, 'call'::text, 'email'::text, 'note'::text])))
);
