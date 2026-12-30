use weavon_living::*;
#[test]
fn exact_tails_and_extreme_medians() -> Result<()> {
    let f = &mut budget();
    let result = paired_sign_95(&[0, 1, 2, 3, 4, 5, 6], f)?.ok_or(Error::Invalid)?;
    assert_eq!(
        result,
        SignTest {
            direction: Direction::Up,
            num: 1,
            den: 32,
            ci_low: 1,
            ci_high: 6,
            significant: true
        }
    );
    let mixed = paired_sign_95(&[-3, -2, -1, 3, 4, 5], f)?.ok_or(Error::Invalid)?;
    assert_eq!(
        (mixed.num, mixed.den, mixed.direction, mixed.significant),
        (1, 1, Direction::Up, false)
    );
    let extreme = paired_sign_95(&[i128::MIN; 120], f)?.ok_or(Error::Invalid)?;
    assert_eq!(
        (extreme.num, extreme.den, extreme.direction),
        (1, 1 << 119, Direction::Down)
    );
    assert_eq!(paired_sign_95(&[0, 1, 2, 3, 4, 5], f)?, None);
    assert!(paired_sign_95(&[1; 121], f).is_err());
    assert!(paired_sign_95(&[1; 6], &mut Fuel::new(0, 0, 0)).is_err());
    Ok(())
}
#[test]
fn decimal_rules() -> Result<()> {
    assert_eq!(rounded(-25, -1, 0, Tie::HalfEven)?, -2);
    assert_eq!(rounded(-25, -1, 0, Tie::HalfAwayFromZero)?, -3);
    assert_eq!(rounded(1234567, 0, 3, Tie::HalfEven)?, 1235);
    assert_eq!(rounded(i128::MIN, -30, 30, Tie::HalfEven)?, 0);
    assert_eq!(ratio(1, 4, 2)?, 25);
    assert_eq!(ratio(i128::MIN, i128::MIN, 30)?, 10i128.pow(30));
    assert_eq!(ratio(i128::MIN, 1, 0)?, i128::MIN);
    assert!(ratio(1, 3, 2).is_err());
    assert!(ratio(1, 0, 0).is_err());
    Ok(())
}
