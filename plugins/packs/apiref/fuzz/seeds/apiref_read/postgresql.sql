-- The database of a shop.

SET client_encoding = 'UTF8';

CREATE TYPE public.order_state AS ENUM ('open', 'paid', 'it''s sent');

CREATE TYPE address AS (
    street text,
    city text
);

CREATE DOMAIN email AS text CHECK (VALUE ~ '@');

-- The people that buy things.
CREATE TABLE public.customers (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    email email NOT NULL UNIQUE, -- Used to log in.
    name character varying(80) DEFAULT 'nobody'::character varying NOT NULL,
    tags text[] DEFAULT '{}'::text[],
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE TABLE IF NOT EXISTS public.orders (
    id bigint NOT NULL,
    customer_id bigint NOT NULL REFERENCES public.customers (id) ON DELETE CASCADE,
    state public.order_state DEFAULT 'open' NOT NULL,
    total numeric(10,2) CHECK (total >= 0),
    parent_id bigint,
    CONSTRAINT total_limit CHECK (total < 100000)
);

COMMENT ON TABLE public.orders IS 'One row for each order.';
COMMENT ON COLUMN public.orders.total IS 'The price with tax.';

ALTER TABLE ONLY public.orders
    ADD CONSTRAINT orders_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.orders
    ADD CONSTRAINT orders_parent_fkey FOREIGN KEY (parent_id) REFERENCES public.orders(id) ON UPDATE CASCADE ON DELETE SET NULL;

CREATE INDEX orders_state ON public.orders USING btree (state, lower(id::text) DESC) WHERE (state <> 'paid');

CREATE OR REPLACE VIEW open_orders AS
SELECT id, total
FROM public.orders
WHERE state = 'open';

CREATE FUNCTION touch() RETURNS trigger LANGUAGE plpgsql AS $body$
BEGIN
  CREATE TABLE hidden (id int);
  RETURN NEW;
END;
$body$;

COPY public.customers (id, email) FROM stdin;
1	it's; "broken
\.

CREATE UNIQUE INDEX customers_email ON public.customers (email);
