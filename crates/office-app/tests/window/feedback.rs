//! The bug report over a window.

use std::fs;
use std::thread::sleep;

use crate::printer::{copy_path, stored};
use crate::screen::*;
use crate::tickets::{self, wait_ticket};
use crate::world::*;

const SEND: (u32, u32) = (754, 422);
/// In the screen of the report, but in no control.
const REPORT: ((usize, usize), (usize, usize)) = ((180, 50), (600, 390));
/// The file has the colors of the window. Only a part that moves can be different.
const NEAR: u8 = 8;
const EQUAL_PART: f64 = 0.95;

fn equal_part(left: &[[u8; 3]], right: &[[u8; 3]]) -> f64 {
    assert_eq!(left.len(), right.len());
    let is_near = |(left, right): &(&[u8; 3], &[u8; 3])| {
        let mut colors = left.iter().zip(right.iter());
        colors.all(|(left, right)| left.abs_diff(*right) <= NEAR)
    };
    let equal = left.iter().zip(right).filter(is_near).count();
    equal as f64 / left.len() as f64
}

/// Open the report and wait for it.
fn report(screen: &Screen) {
    let before = screen.area(REPORT.0, REPORT.1);
    screen.key("F10");
    until("the report opens", || {
        (equal_part(&screen.area(REPORT.0, REPORT.1), &before) < EQUAL_PART).then_some(())
    });
    sleep(MOMENT);
}

#[test]
fn a_report_has_the_picture_of_the_window_before_it() {
    let (world, screen, mut app) = office(&[]);
    tickets::open(&screen);
    let before = screen.picture();

    // Escape closes only the report.
    report(&screen);
    screen.key("Escape");
    until("the window is as before", || {
        (equal_part(&screen.picture(), &before) > EQUAL_PART).then_some(())
    });

    report(&screen);
    screen.write("The list is empty");
    screen.key("Return");
    screen.write("Since noon");
    sleep(MOMENT);
    screen.save("report-written");
    screen.click(SEND);
    let ticket = wait_ticket(&world, 1, "the report is a ticket", |_| true);
    assert_eq!(ticket.title, "The list is empty");
    assert_eq!(
        ticket.body,
        "The list is empty\nSince noon\n\n![screenshot.png](attachment:screenshot.png)"
    );
    let [attachment] = ticket.attachments.as_slice() else {
        panic!("{:?}", ticket.attachments);
    };
    assert_eq!(attachment.name, "screenshot.png");
    let path = copy_path(&world, stored(&world).get(attachment.file).unwrap());
    let shot = image::load_from_memory(&fs::read(path).unwrap())
        .unwrap()
        .into_rgb8();
    assert_eq!(shot.width() as usize, WIDTH);
    let shot: Vec<[u8; 3]> = shot.pixels().map(|pixel| pixel.0).collect();
    let part = equal_part(&shot, &before);
    assert!(part > EQUAL_PART, "{part}");
    sleep(MOMENT);
    screen.save("report-sent");
    end(&world, &mut app);
}
