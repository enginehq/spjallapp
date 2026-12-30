//! Many messages in a short time.

mod together;

use spjallapp_model::*;
use together::{Device, said, servers};

#[tokio::test(flavor = "multi_thread")]
async fn all_of_many_messages_arrive_in_order() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.open().await;
    bjorn.accept().await;
    anna.joined(2).await;
    for part in 0..4 {
        let all: Vec<_> = (0..25).map(|i| format!("filler {part} {i}")).collect();
        for words in &all {
            anna.say(words);
        }
        for device in [&anna, &bjorn] {
            device
                .until("all of them, in order", |view| {
                    let lines = &view.open.as_ref()?.lines;
                    let there = lines.iter().filter_map(|line| match &line.what {
                        What::Message(message) => said(message),
                        _ => None,
                    });
                    let start = format!("filler {part} ");
                    there.filter(|words| words.starts_with(&start)).eq(&all).then_some(())
                })
                .await;
        }
    }
}
