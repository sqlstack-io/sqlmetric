CREATE SCHEMA marts;
CREATE TABLE marts.dim_customers (customer_id INTEGER, region VARCHAR);
INSERT INTO marts.dim_customers VALUES (1, 'EMEA'), (2, 'EMEA'), (3, 'AMER'), (4, 'APAC');
CREATE TABLE marts.fct_orders (
    order_id INTEGER, customer_id INTEGER, ordered_at DATE, channel VARCHAR, status VARCHAR, amount DECIMAL(12, 2)
);
INSERT INTO marts.fct_orders VALUES
    (1, 1, '2025-01-14', 'web', 'paid', 120.00),
    (2, 2, '2025-01-20', 'store', 'paid', 80.00),
    (3, 3, '2025-02-03', 'web', 'paid', 200.00),
    (4, 4, '2025-02-17', 'web', 'cancelled', 60.00),
    (5, 1, '2026-01-09', 'web', 'paid', 150.00),
    (6, 2, '2026-01-22', 'store', 'paid', 90.00),
    (7, 3, '2026-01-28', 'web', 'paid', 60.00),
    (8, 3, '2026-02-05', 'web', 'paid', 240.00),
    (9, 4, '2026-02-11', 'store', 'paid', 100.00),
    (10, 1, '2026-02-19', 'web', 'cancelled', 75.00);
CREATE TABLE marts.dim_dates AS
SELECT CAST(range AS DATE) AS date_day FROM range(DATE '2025-01-01', DATE '2027-01-01', INTERVAL 1 DAY);
